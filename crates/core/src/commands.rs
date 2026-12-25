//! The commands: what each is called, which keys it has, whether it can run now and why not, and the
//! menus made of them (`docs/ARCHITECTURE.md` §9.6, `docs/DESIGN.md` §3.12, §3.14 and §4.1). The palette,
//! the menus, the toolbar and the shortcut list all read this one list, so they never disagree.
//!
//! Plain data and rules, without a task: the interface calls it on its own thread.

mod mac;
mod places;

use std::fmt;

use my_mail_model::{
    AccountId, CategoryName, Classification, FolderId, FolderName, FolderRole, ListScope,
};

pub use self::mac::signs;
pub use self::places::{KeyPlace, PLACE_KEYS, PlaceKey, place_key, place_keys};
use crate::mail::SelectionFacts;

/// Where a command is listed among the shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    /// What is done to messages.
    Messages,
    /// New messages and answers.
    Writing,
    /// Other places.
    GoTo,
    /// What is done to folders.
    Folders,
    /// Which messages.
    Selecting,
    /// The window.
    Window,
    /// The calendar's own keys.
    Calendar,
    /// The contacts' own.
    Contacts,
    /// Those on a rule.
    Rules,
}

impl Group {
    /// Its title as drawn.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Messages => "Messages",
            Self::Writing => "Writing",
            Self::GoTo => "Go to",
            Self::Folders => "Folders",
            Self::Selecting => "Selecting",
            Self::Window => "Window",
            Self::Calendar => "Calendar",
            Self::Contacts => "Contacts",
            Self::Rules => "Rules",
        }
    }

    /// Whose own keys these are; `None` for the keys of commands and of what is chosen anywhere.
    #[must_use]
    pub fn place(self) -> Option<KeyPlace> {
        KeyPlace::ALL
            .into_iter()
            .find(|place| place.group() == self)
    }

    /// Its column in the shortcut list, but for that of the present place, which comes first of all.
    #[must_use]
    pub const fn column(self) -> usize {
        match self {
            Self::Messages | Self::Writing | Self::Contacts => 0,
            Self::GoTo | Self::Folders | Self::Rules => 1,
            Self::Selecting | Self::Window | Self::Calendar => 2,
        }
    }
}

/// What a command acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum On {
    /// The selected messages.
    Messages,
    /// The folder in focus, or the open one.
    Folder,
    /// Neither.
    Window,
}

/// A command.
#[derive(Debug, Clone, Copy)]
pub struct Command {
    /// Which.
    pub id: CommandId,
    /// Its name; [`label`] is what it is called in a situation.
    pub name: &'static str,
    /// Its keys on Linux and Windows, the one shown first.
    pub keys: &'static [&'static str],
    /// Its group.
    pub group: Group,
    /// What it acts on.
    pub on: On,
    /// Its icon's name; empty without one.
    pub icon: &'static str,
    /// Other words that find it.
    pub words: &'static [&'static str],
}

impl Command {
    /// Its keys on the system my-mail runs on, the one shown first.
    #[must_use]
    pub const fn own_keys(&self) -> &'static [&'static str] {
        self.keys_on(Keyboard::OWN)
    }

    /// Its keys on that system.
    #[must_use]
    pub const fn keys_on(&self, keyboard: Keyboard) -> &'static [&'static str] {
        match mac::keys(self.id) {
            Some(keys) if matches!(keyboard, Keyboard::Mac) => keys,
            _ => self.keys,
        }
    }

    const fn first_on(&self, keyboard: Keyboard) -> &'static str {
        match self.keys_on(keyboard) {
            [first, ..] => first,
            [] => "",
        }
    }

    /// The key that is shown, "" without one.
    #[must_use]
    pub const fn shown_keys(&self) -> &'static str {
        self.first_on(Keyboard::OWN)
    }
}

/// Whose keys: the systems have habits and keys of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keyboard {
    /// Linux.
    Linux,
    /// The same, and what Windows itself has for a window.
    Windows,
    /// A Mac.
    Mac,
}

impl Keyboard {
    /// The one of the system my-mail runs on.
    pub const OWN: Self = if cfg!(windows) {
        Self::Windows
    } else if cfg!(target_os = "macos") {
        Self::Mac
    } else {
        Self::Linux
    };
}

macro_rules! commands {
    ($($id:ident $text:literal $name:literal $group:ident $on:ident $icon:literal
        [$($key:literal),*] [$($word:literal),*];)*) => {
        /// Names a command.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[non_exhaustive]
        pub enum CommandId {
            $(#[doc = $name] $id,)*
        }

        impl CommandId {
            /// Its id in the interface.
            #[must_use]
            pub const fn id(self) -> &'static str {
                match self { $(Self::$id => $text,)* }
            }
        }

        /// Every command.
        pub const COMMANDS: &[Command] = &[$(Command {
            id: CommandId::$id,
            name: $name,
            keys: &[$($key),*],
            group: Group::$group,
            on: On::$on,
            icon: $icon,
            words: &[$($word),*],
        },)*];
    };
}

commands! {
    Archive "archive" "Archive" Messages Messages "archive" ["Backspace"] ["done", "keep"];
    Delete "delete" "Delete" Messages Messages "delete" ["Delete"] ["trash", "remove", "bin"];
    DeleteForever "delete-forever" "Delete permanently…" Messages Messages "delete" ["Shift+Delete"]
        ["erase", "destroy", "forever"];
    Move "move" "Move to…" Messages Messages "move" ["Ctrl+Shift+V"] ["file", "folder"];
    MoveToInbox "move-to-inbox" "Move to Inbox" Messages Messages "inbox" [] ["restore", "recover", "unarchive"];
    Snooze "snooze" "Snooze…" Messages Messages "snooze" ["Ctrl+H"] ["later", "remind", "hold", "postpone"];
    Unsnooze "unsnooze" "Unsnooze" Messages Messages "snooze" [] ["wake"];
    ToggleFlag "toggle-flag" "Flag" Messages Messages "flag" ["Insert"] ["star", "follow up", "important", "unflag"];
    FlagDate "flag-date" "Flag with a date…" Messages Messages "flag" [] ["due", "deadline", "task", "follow up"];
    MarkRead "mark-read" "Mark as read" Messages Messages "mail" ["Ctrl+Q"] ["seen"];
    MarkUnread "mark-unread" "Mark as unread" Messages Messages "mail" ["Ctrl+U"] ["new", "unseen"];
    Categories "categories" "Categories…" Messages Messages "tag" [] ["label", "tag", "colour", "color"];
    RemoveLabel "remove-label" "Remove the label" Messages Messages "tag" [] ["untag"];
    MoveToOther "move-to-other" "Move to Other" Messages Messages "move" [] ["focused", "unimportant"];
    MoveToFocused "move-to-focused" "Move to Focused" Messages Messages "move" [] ["other", "important"];
    Junk "junk" "Mark as junk" Messages Messages "block" [] ["spam", "phishing"];
    MakeRule "make-rule" "Always do this with such mail…" Messages Messages "sort" [] ["rule", "filter", "sort", "automatic"];
    NotJunk "not-junk" "Not junk" Messages Messages "inbox" [] ["spam", "restore"];
    Undo "undo" "Undo" Messages Window "undo" ["Ctrl+Z"] ["back", "revert"];
    AcceptInvitation "accept-invitation" "Accept the invitation" Messages Messages "calendar" [] ["yes", "meeting", "rsvp"];
    TentativeInvitation "tentative-invitation" "Accept as tentative" Messages Messages "calendar" [] ["maybe", "meeting", "rsvp"];
    DeclineInvitation "decline-invitation" "Decline the invitation" Messages Messages "calendar" [] ["no", "meeting", "rsvp"];
    ProposeTime "propose-time" "Propose a new time…" Messages Messages "calendar" [] ["meeting", "reschedule", "move", "another"];
    BlockPictures "block-pictures" "Block pictures from this sender" Messages Messages "block" [] ["images", "remote"];
    SaveAs "save-as" "Save as file…" Messages Messages "download" [] ["export", "eml", "download"];
    ViewSource "view-source" "View source" Messages Messages "code" [] ["headers", "raw", "original"];

    NewMail "new-mail" "New mail" Writing Window "pencil" ["Ctrl+N", "Ctrl+Shift+M"] ["compose", "write", "message"];
    NewEvent "new-event" "New event" Writing Window "calendar" ["Ctrl+Shift+A"] ["appointment"];
    NewContact "new-contact" "New contact" Writing Window "person" ["Ctrl+Shift+C"] ["somebody"];
    OpenWindow "open-window" "Open in its own window" Messages Messages "" ["Ctrl+O"] ["separate", "pop out", "double click"];
    Reply "reply" "Reply" Writing Messages "reply" ["Ctrl+R"] ["answer", "respond"];
    ReplyAll "reply-all" "Reply all" Writing Messages "reply-all" ["Ctrl+Shift+R"] ["answer", "respond"];
    Forward "forward" "Forward" Writing Messages "forward" ["Ctrl+F"] ["send on"];

    Search "search" "Search" GoTo Window "search" ["Ctrl+E", "F3"] ["find", "look for"];
    GoToInbox "go-to-inbox" "Go to Inbox" GoTo Window "inbox" ["Ctrl+Shift+I"] ["home"];
    GoToFolder "go-to-folder" "Go to folder…" GoTo Window "folder" ["Ctrl+Y"] ["open"];
    NextMessage "next-message" "Next message" GoTo Window "" ["Ctrl+."] ["down", "older"];
    PreviousMessage "previous-message" "Previous message" GoTo Window "" ["Ctrl+Shift+."] ["up", "newer"];
    NextTab "next-tab" "Focused or Other" GoTo Window "" ["Ctrl+Tab"] ["switch", "tab"];
    PreviousTab "previous-tab" "Other or Focused" GoTo Window "" ["Ctrl+Shift+Tab"] [];
    NextPane "next-pane" "Next pane" GoTo Window "" ["F6"] ["focus"];
    PreviousPane "previous-pane" "Previous pane" GoTo Window "" ["Shift+F6"] ["focus"];
    ShowMail "show-mail" "Mail" GoTo Window "mail" ["Ctrl+1"] ["messages"];
    ShowCalendar "show-calendar" "Calendar" GoTo Window "calendar" ["Ctrl+2"] ["agenda", "meetings", "events"];
    ShowContacts "show-contacts" "Contacts" GoTo Window "people" ["Ctrl+3"] ["people", "address book", "addresses"];

    NewFolder "new-folder" "New folder" Folders Window "folder" ["Ctrl+Shift+E"] ["create", "add"];
    NewFolderInside "new-folder-inside" "New folder inside" Folders Folder "folder" [] ["create", "subfolder", "add"];
    RenameFolder "rename-folder" "Rename folder" Folders Folder "pencil" ["F2"] ["name"];
    DeleteFolder "delete-folder" "Delete folder" Folders Folder "delete" [] ["remove", "trash"];
    MarkAllRead "mark-all-read" "Mark all as read" Folders Folder "mail" [] ["clear", "seen", "catch up"];
    EmptyFolder "empty-folder" "Empty folder" Folders Folder "delete" [] ["clear", "purge", "delete all", "trash"];
    AddFavourite "add-favourite" "Add to Favourites" Folders Folder "star" [] ["favorite", "pin", "star"];
    RemoveFavourite "remove-favourite" "Remove from Favourites" Folders Folder "star" [] ["favorite", "unpin", "star"];
    ManageCategories "manage-categories" "Manage categories…" Folders Window "tag" [] ["label", "tag", "colour", "color"];

    CommandPalette "command-palette" "Command palette" Window Window "command" ["Ctrl+K", "Ctrl+Shift+P"] [];
    ToggleFolders "toggle-folders" "Folder list" Window Window "" ["Ctrl+B"] ["sidebar", "hide", "show"];
    ToggleReadingPane "toggle-reading-pane" "Reading pane" Window Window "panes" ["Ctrl+Shift+B"] ["preview", "hide", "show"];
    MainMenu "main-menu" "Main menu" Window Window "lines" ["F10"] ["hamburger"];
    SyncNow "sync-now" "Sync now" Window Window "retry" ["F9", "F5"] ["refresh", "check mail", "send and receive", "update"];
    ZoomIn "zoom-in" "Zoom in" Window Window "" ["Ctrl++", "Ctrl+="] ["larger", "bigger"];
    ZoomOut "zoom-out" "Zoom out" Window Window "" ["Ctrl+-"] ["smaller"];
    ZoomReset "zoom-reset" "Actual size" Window Window "" ["Ctrl+0"] ["zoom", "reset", "100%"];
    AutomaticReplies "automatic-replies" "Automatic replies…" Window Window "away" [] ["out of office", "vacation", "holiday", "away"];
    OpenSharedCalendar "open-shared-calendar" "Open a shared calendar…" Window Window "calendar" [] ["colleague", "somebody else's"];
    ImportExport "import-export" "Import and export…" Window Window "save" [] ["bring in", "old mail", "backup", "outlook", "thunderbird", "mbox", "pst", "eml"];
    OpenSettings "open-settings" "Settings" Window Window "settings" ["Ctrl+,"] ["preferences", "options"];
    Shortcuts "shortcuts" "Keyboard shortcuts" Window Window "keyboard" ["?", "Ctrl+?", "F1"] ["keys", "help", "hotkeys"];
    NewVersion "new-version" "Check for a new version…" Window Window "new-version" [] ["update", "upgrade", "newer"];
    About "about" "About my-mail" Window Window "info" [] ["version", "licence", "license", "help"];
    AddAccount "add-account" "Add an account" Window Window "person" [] ["sign in", "log in"];
    DarkTheme "dark-theme" "Use the dark theme" Window Window "appearance" [] ["night", "black", "appearance"];
    LightTheme "light-theme" "Use the light theme" Window Window "appearance" [] ["day", "white", "dark", "appearance"];
    SystemTheme "system-theme" "Use the system's theme" Window Window "appearance" [] ["auto", "dark", "light", "appearance"];
    Quit "quit" "Quit" Window Window "" [] ["exit", "close"];
}

/// The command `id` names.
#[must_use]
pub fn command(id: CommandId) -> &'static Command {
    // The enum and the list are made of the same lines, in the same order.
    &COMMANDS[id as usize]
}

/// The command with this id in the interface.
#[must_use]
pub fn find(id: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|command| command.id.id() == id)
}

/// A folder a command is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderFacts {
    /// The folder.
    pub id: FolderId,
    /// Its name.
    pub name: FolderName,
    /// Its role.
    pub role: FolderRole,
    /// Whether it is Deleted Items or inside it.
    pub in_trash: bool,
    /// Whether it is among the favourites.
    pub favourite: bool,
    /// Its unread messages.
    pub unread: u32,
    /// All its messages.
    pub total: u32,
}

/// What is so when a command is to run: the interface fills it from the events.
#[derive(Debug, Clone, Default)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub struct Situation {
    /// The selection, as it was last described; the default without one.
    pub selection: SelectionFacts,
    /// The role of the folder all selected messages are in; `None` when they are in several.
    pub selected_in: Option<FolderRole>,
    /// Whether that folder is Deleted Items or inside it.
    pub selected_in_trash: bool,
    /// The folder in focus, or the open one; `None` for All inboxes, Flagged and Drafts.
    pub folder: Option<FolderFacts>,
    /// The open list.
    pub list: Option<ListScope>,
    /// Whether the selected messages are looked at in a label's own list.
    pub in_label: bool,
    /// Whether the account that categories are chosen in has labels in their place.
    pub labels: bool,
    /// How many of its messages are unread.
    pub list_unread: u32,
    /// Whether it has Focused and Other.
    pub tabs: bool,
    /// Whether the account of the selected messages has none, wherever they are shown: All inboxes shows several accounts.
    pub not_sorted: bool,
    /// Whether the message shown is an invitation that can be answered.
    pub invitation: bool,
    /// Whether another time can be proposed for it.
    pub takes_proposals: bool,
    /// Whether pictures of its sender are always shown.
    pub pictures_allowed: bool,
    /// Whether there is something to undo.
    pub can_undo: bool,
    /// Whether what is read has one message to answer, though all of its conversation is selected.
    pub one_to_answer: bool,
    /// Whether the message is open, and still shown as unread only because my-mail is about to mark it.
    pub read_soon: bool,
    /// Whether every account has to sign in again.
    pub signed_out: bool,
    /// Whether no account can have automatic replies.
    pub no_replies: bool,
    /// Whether at no account a colleague's calendar can be opened.
    pub no_shared_calendars: bool,
    /// Whether there is no reading pane to hide or show: outside the mail, and where the window has
    /// room for one pane only.
    pub no_reading_pane: bool,
}

/// Why a command cannot run now. `Display` is the reason as drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Unavailable {
    /// Nothing is selected.
    NothingSelected,
    /// Only drafts are that the server does not have: they are opened and thrown away, nothing else.
    OnlyHere,
    /// It is for one message.
    OneMessage,
    /// No folder is open or in focus.
    NoFolder,
    /// A folder every mailbox has.
    KeepsName(FolderName),
    /// The same.
    CannotBeDeleted(FolderName),
    /// Everything is read, or unread.
    Already(&'static str),
    /// There is nothing in the folder.
    FolderEmpty,
    /// The messages are there already.
    InInbox,
    /// They are not in Junk Email.
    NotInJunk,
    /// They are not snoozed.
    NotSnoozed,
    /// The mail there cannot be snoozed, archived, or marked as junk.
    NotFrom(&'static str),
    /// The list has no Focused and Other.
    NoTabs,
    /// The message is no invitation.
    NoInvitation,
    /// No other time can be proposed for the meeting.
    NoProposals,
    /// The sender's pictures are blocked as it is.
    PicturesBlocked,
    /// The history is empty.
    NothingToUndo,
    /// No account can be reached: each has to sign in again.
    SignedOut,
    /// No account can have automatic replies.
    NoReplies,
    /// At no account a colleague's calendar can be opened.
    NoSharedCalendars,
    /// There is no reading pane to hide or show.
    NoReadingPane,
}

impl fmt::Display for Unavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NothingSelected => f.write_str("Select a message first"),
            Self::OnlyHere => f.write_str("Only on this computer"),
            Self::OneMessage => f.write_str("Select only one message"),
            Self::NoFolder => f.write_str("Open a folder first"),
            Self::KeepsName(name) => write!(f, "{} keeps its name", name.as_str()),
            Self::CannotBeDeleted(name) => write!(f, "{} cannot be deleted", name.as_str()),
            Self::Already(state) => write!(f, "Already {state}"),
            Self::FolderEmpty => f.write_str("The folder is empty"),
            Self::InInbox => f.write_str("Already in Inbox"),
            Self::NotInJunk => f.write_str("Not in Junk Email"),
            Self::NotSnoozed => f.write_str("Not snoozed"),
            Self::NotFrom(place) => write!(f, "Not from {place}"),
            Self::NoTabs => f.write_str("Only in the Inbox"),
            Self::NoInvitation => f.write_str("Not an invitation"),
            Self::NoProposals => f.write_str("Not for this meeting"),
            Self::PicturesBlocked => f.write_str("Pictures are blocked already"),
            Self::NothingToUndo => f.write_str("Nothing to undo yet"),
            Self::SignedOut => f.write_str("Sign in again first"),
            Self::NoReplies | Self::NoSharedCalendars => f.write_str("Not in any of your accounts"),
            Self::NoReadingPane => f.write_str("No reading pane here"),
        }
    }
}

/// How many are selected, with the drafts that only this computer has, which
/// [`messages`](SelectionFacts::messages) does not count.
#[must_use]
pub fn selected(facts: &SelectionFacts) -> u32 {
    let here = u32::try_from(facts.drafts_here.len()).unwrap_or(u32::MAX);
    facts.messages.saturating_add(here)
}

/// Whether `id` can run on these drafts, which only this computer has.
fn on_drafts_here(id: CommandId, drafts: usize) -> Result<(), Unavailable> {
    match (id, drafts) {
        (_, 0) => Err(Unavailable::NothingSelected),
        (CommandId::Delete, _) | (CommandId::OpenWindow, 1) => Ok(()),
        (CommandId::OpenWindow, _) => Err(Unavailable::OneMessage),
        _ => Err(Unavailable::OnlyHere),
    }
}

fn unless(problem: bool, why: Unavailable) -> Result<(), Unavailable> {
    if problem { Err(why) } else { Ok(()) }
}

/// Whether `id` can run on the open folder.
fn on_folder(id: CommandId, now: &Situation) -> Result<(), Unavailable> {
    let Some(folder) = &now.folder else {
        return Err(Unavailable::NoFolder);
    };
    let standard = folder.role != FolderRole::Regular;
    match id {
        CommandId::RenameFolder => unless(standard, Unavailable::KeepsName(folder.name.clone())),
        CommandId::DeleteFolder => {
            unless(standard, Unavailable::CannotBeDeleted(folder.name.clone()))
        }
        CommandId::EmptyFolder => unless(folder.total == 0, Unavailable::FolderEmpty),
        CommandId::AddFavourite => unless(folder.favourite, Unavailable::Already("in Favourites")),
        CommandId::RemoveFavourite => {
            unless(!folder.favourite, Unavailable::Already("not in Favourites"))
        }
        _ => Ok(()),
    }
}

/// Whether `id` can run now.
///
/// # Errors
///
/// Why it cannot.
pub fn availability(id: CommandId, now: &Situation) -> Result<(), Unavailable> {
    let facts = &now.selection;
    if command(id).on == On::Messages && facts.messages == 0 {
        return on_drafts_here(id, facts.drafts_here.len());
    }
    let role = now.selected_in;
    let place = |wanted: FolderRole, name| unless(role == Some(wanted), Unavailable::NotFrom(name));
    match id {
        CommandId::Archive => unless(
            role == Some(FolderRole::Archive),
            Unavailable::Already("in Archive"),
        ),
        CommandId::MoveToInbox => unless(role == Some(FolderRole::Inbox), Unavailable::InInbox),
        CommandId::Snooze => {
            unless(now.selected_in_trash, Unavailable::NotFrom("Deleted Items"))?;
            place(FolderRole::JunkEmail, "Junk Email")?;
            place(FolderRole::Drafts, "Drafts")
        }
        // The menus and the palette leave it out then.
        CommandId::RemoveLabel => unless(!now.in_label, Unavailable::NoFolder),
        CommandId::Unsnooze => unless(facts.snoozed == 0, Unavailable::NotSnoozed),
        CommandId::MarkRead => unless(facts.unread == 0, Unavailable::Already("read")),
        // One that is about to count as read can be kept unread.
        CommandId::MarkUnread => unless(
            facts.unread == facts.messages && !now.read_soon,
            Unavailable::Already("unread"),
        ),
        CommandId::MoveToOther => {
            unless(!now.tabs || now.not_sorted, Unavailable::NoTabs)?;
            unless(facts.focused == 0, Unavailable::Already("in Other"))
        }
        CommandId::MoveToFocused => {
            unless(!now.tabs || now.not_sorted, Unavailable::NoTabs)?;
            unless(facts.other == 0, Unavailable::Already("in Focused"))
        }
        CommandId::Junk => {
            place(FolderRole::JunkEmail, "Junk Email")?;
            place(FolderRole::Drafts, "Drafts")?;
            place(FolderRole::SentItems, "Sent Items")
        }
        CommandId::NotJunk => unless(role != Some(FolderRole::JunkEmail), Unavailable::NotInJunk),
        CommandId::Undo => unless(!now.can_undo, Unavailable::NothingToUndo),
        CommandId::SyncNow => unless(now.signed_out, Unavailable::SignedOut),
        CommandId::AutomaticReplies => unless(now.no_replies, Unavailable::NoReplies),
        CommandId::OpenSharedCalendar => {
            unless(now.no_shared_calendars, Unavailable::NoSharedCalendars)
        }
        CommandId::ToggleReadingPane => unless(now.no_reading_pane, Unavailable::NoReadingPane),
        CommandId::Reply | CommandId::ReplyAll | CommandId::Forward => {
            place(FolderRole::Drafts, "Drafts")?;
            unless(
                facts.messages > 1 && !now.one_to_answer,
                Unavailable::OneMessage,
            )
        }
        CommandId::MakeRule => {
            place(FolderRole::JunkEmail, "Junk Email")?;
            place(FolderRole::Drafts, "Drafts")?;
            place(FolderRole::SentItems, "Sent Items")?;
            unless(now.selected_in_trash, Unavailable::NotFrom("Deleted Items"))?;
            unless(
                facts.messages > 1 && !now.one_to_answer,
                Unavailable::OneMessage,
            )
        }
        CommandId::SaveAs | CommandId::ViewSource => {
            unless(facts.messages > 1, Unavailable::OneMessage)
        }
        CommandId::BlockPictures => {
            unless(facts.messages > 1, Unavailable::OneMessage)?;
            unless(!now.pictures_allowed, Unavailable::PicturesBlocked)
        }
        CommandId::AcceptInvitation
        | CommandId::TentativeInvitation
        | CommandId::DeclineInvitation
        | CommandId::ProposeTime => {
            unless(facts.messages > 1, Unavailable::OneMessage)?;
            unless(!now.invitation, Unavailable::NoInvitation)?;
            let proposes = id == CommandId::ProposeTime;
            unless(proposes && !now.takes_proposals, Unavailable::NoProposals)
        }
        CommandId::NextTab | CommandId::PreviousTab => unless(!now.tabs, Unavailable::NoTabs),
        CommandId::MarkAllRead => {
            let unread = match &now.folder {
                Some(folder) => folder.unread,
                None if now.list.is_some() => now.list_unread,
                None => return Err(Unavailable::NoFolder),
            };
            unless(unread == 0, Unavailable::Already("read"))
        }
        CommandId::NewFolderInside
        | CommandId::RenameFolder
        | CommandId::DeleteFolder
        | CommandId::EmptyFolder
        | CommandId::AddFavourite
        | CommandId::RemoveFavourite => on_folder(id, now),
        _ => Ok(()),
    }
}

/// What `Insert` does to the selection: flags it, unless all of it is flagged.
#[must_use]
pub fn flags(now: &Situation) -> bool {
    now.selection.messages == 0 || now.selection.flagged < now.selection.messages
}

/// What a command is called in `now`: it says what it does to what is selected.
#[must_use]
pub fn label(id: CommandId, now: &Situation) -> String {
    let messages = now.selection.messages;
    match id {
        CommandId::Archive if messages > 1 => format!("Archive {messages} messages"),
        CommandId::Delete if now.selected_in_trash => {
            command(CommandId::DeleteForever).name.to_owned()
        }
        // It throws the drafts away too that only this computer has.
        CommandId::Delete if selected(&now.selection) > 1 => {
            format!("Delete {} messages", selected(&now.selection))
        }
        CommandId::ToggleFlag if !flags(now) => "Clear flag".to_owned(),
        CommandId::Snooze if now.selection.snoozed > 0 => "Change the time…".to_owned(),
        CommandId::Categories if now.labels => "Labels…".to_owned(),
        CommandId::ManageCategories if now.labels => "Manage labels…".to_owned(),
        CommandId::EmptyFolder => match &now.folder {
            // It asks: nothing of this can be undone.
            Some(folder) if asks_to_empty(folder) => {
                format!("Empty {}…", folder.name.as_str())
            }
            _ => command(id).name.to_owned(),
        },
        CommandId::DeleteFolder if now.folder.as_ref().is_some_and(|folder| folder.in_trash) => {
            "Delete folder permanently…".to_owned()
        }
        id => command(id).name.to_owned(),
    }
}

/// Whether emptying `folder` deletes for good.
#[must_use]
pub fn asks_to_empty(folder: &FolderFacts) -> bool {
    folder.in_trash || folder.role == FolderRole::JunkEmail
}

/// A line of a menu. A line is drawn between two groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuLine {
    /// Its group.
    pub group: usize,
    /// The command.
    pub command: CommandId,
    /// What it is called now.
    pub text: String,
    /// Its keys, or none.
    pub keys: &'static str,
    /// Its icon.
    pub icon: &'static str,
    /// Whether it cannot be taken back: it is drawn in `negative`.
    pub destructive: bool,
    /// Whether it can be done now: only the main menu shows what cannot.
    pub available: bool,
}

/// The lines of `groups` that can run now, and that the interface has (`offered`).
fn lines(
    groups: &[&[CommandId]],
    now: &Situation,
    offered: impl Fn(CommandId) -> bool,
) -> Vec<MenuLine> {
    let mut lines: Vec<MenuLine> = Vec::new();
    let mut group = 0;
    for commands in groups {
        let before = lines.len();
        for &id in *commands {
            if !offered(id) || availability(id, now).is_err() {
                continue;
            }
            let command = command(id);
            let destructive = match id {
                CommandId::DeleteForever => true,
                CommandId::Delete => now.selected_in_trash,
                CommandId::EmptyFolder => now.folder.as_ref().is_some_and(asks_to_empty),
                CommandId::DeleteFolder => now.folder.as_ref().is_some_and(|one| one.in_trash),
                _ => false,
            };
            lines.push(MenuLine {
                group,
                command: id,
                text: match id {
                    // In its own menu nobody needs to be told that it is a folder.
                    CommandId::RenameFolder => "Rename".to_owned(),
                    id => label(id, now),
                },
                keys: match id {
                    CommandId::DeleteFolder => "Delete",
                    _ => command.shown_keys(),
                },
                icon: command.icon,
                destructive,
                available: true,
            });
        }
        if lines.len() > before {
            group += 1;
        }
    }
    lines
}

const FOCUS: &[CommandId] = &[
    CommandId::MoveToOther,
    CommandId::MoveToFocused,
    CommandId::Junk,
];

/// The same in the menu of the messages themselves, with what is to happen to others like them.
const SORTING: &[CommandId] = &[
    CommandId::MoveToOther,
    CommandId::MoveToFocused,
    CommandId::Junk,
    CommandId::MakeRule,
];

/// The menu of the selected messages. `offered` says which commands the interface has.
#[must_use]
pub fn message_menu(now: &Situation, offered: impl Fn(CommandId) -> bool) -> Vec<MenuLine> {
    use CommandId as C;
    const MARKS: &[CommandId] = &[
        C::MarkRead,
        C::MarkUnread,
        C::ToggleFlag,
        C::FlagDate,
        C::Categories,
        C::RemoveLabel,
    ];
    if now.selected_in_trash {
        return lines(
            &[&[C::MoveToInbox, C::Move], MARKS, &[C::Delete]],
            now,
            offered,
        );
    }
    match now.selected_in {
        Some(FolderRole::JunkEmail) => lines(
            &[
                &[C::NotJunk, C::Delete, C::Move],
                MARKS,
                &[C::DeleteForever],
            ],
            now,
            offered,
        ),
        Some(FolderRole::Archive) => lines(
            &[
                &[C::MoveToInbox, C::Delete, C::Move, C::Snooze],
                &[C::Reply, C::ReplyAll, C::Forward],
                MARKS,
                &[C::Junk, C::MakeRule],
            ],
            now,
            offered,
        ),
        _ => lines(
            &[
                &[C::Reply, C::ReplyAll, C::Forward],
                &[C::Archive, C::Delete, C::Move, C::Snooze, C::Unsnooze],
                MARKS,
                SORTING,
            ],
            now,
            offered,
        ),
    }
}

/// The reading toolbar's More menu.
#[must_use]
pub fn more_menu(now: &Situation, offered: impl Fn(CommandId) -> bool) -> Vec<MenuLine> {
    use CommandId as C;
    lines(
        &[
            &[C::Categories, C::FlagDate],
            FOCUS,
            &[C::BlockPictures, C::SaveAs, C::ViewSource],
        ],
        now,
        offered,
    )
}

/// What the reading pane offers for several selected messages.
#[must_use]
pub fn several_actions(now: &Situation, offered: impl Fn(CommandId) -> bool) -> Vec<MenuLine> {
    use CommandId as C;
    let mut lines = lines(
        &[&[
            C::NotJunk,
            C::Archive,
            C::Delete,
            C::Move,
            C::MarkRead,
            C::ToggleFlag,
            C::Snooze,
            C::Categories,
            C::Junk,
        ]],
        now,
        offered,
    );
    // The number is in the headline over them.
    for line in &mut lines {
        if matches!(line.command, C::Archive | C::Delete) && !line.destructive {
            command(line.command).name.clone_into(&mut line.text);
        }
    }
    lines
}

/// The menu of the folder in `now`. "Open" is the interface's own first line.
#[must_use]
pub fn folder_menu(now: &Situation, offered: impl Fn(CommandId) -> bool) -> Vec<MenuLine> {
    use CommandId as C;
    lines(
        &[
            &[C::NewFolderInside, C::RenameFolder, C::DeleteFolder],
            &[C::MarkAllRead, C::EmptyFolder],
            &[C::AddFavourite, C::RemoveFavourite],
        ],
        now,
        offered,
    )
}

/// The main menu (`docs/DESIGN.md` §3.1): what belongs to the whole program. What cannot be done now is
/// shown and rests, so that the menu is always the same; `offered` says which commands the interface has.
#[must_use]
pub fn main_menu(now: &Situation, offered: impl Fn(CommandId) -> bool) -> Vec<MenuLine> {
    use CommandId as C;
    let groups: [&[CommandId]; 4] = [
        &[C::SyncNow, C::CommandPalette],
        &[C::AutomaticReplies, C::ImportExport],
        &[C::OpenSettings, C::Shortcuts],
        &[C::NewVersion, C::About],
    ];
    let line = |group, id: CommandId| MenuLine {
        group,
        command: id,
        text: match id {
            C::CommandPalette => "Command palette…".to_owned(),
            id => label(id, now),
        },
        keys: command(id).shown_keys(),
        icon: command(id).icon,
        destructive: false,
        available: availability(id, now).is_ok(),
    };
    groups
        .into_iter()
        .map(|ids| ids.iter().filter(|id| offered(**id)).collect::<Vec<_>>())
        .filter(|ids| !ids.is_empty())
        .enumerate()
        .flat_map(|(group, ids)| ids.into_iter().map(move |id| line(group, *id)))
        .collect()
}

/// Lines of the folder pane's menus that are the pane's own, not commands.
pub mod pane {
    /// Opens the row.
    pub const OPEN: &str = "open";
    /// Closes an account.
    pub const COLLAPSE: &str = "collapse";
    /// Opens an account.
    pub const EXPAND: &str = "expand";
    /// Opens an account's automatic replies.
    pub const AUTOMATIC_REPLIES: &str = "automatic-replies";
    /// Signs an account in again.
    pub const SIGN_IN_AGAIN: &str = "sign-in-again";
    /// Moves an account or a favourite up.
    pub const MOVE_UP: &str = "move-up";
    /// Moves an account or a favourite down.
    pub const MOVE_DOWN: &str = "move-down";
    /// Opens a favourite where it is.
    pub const SHOW_IN_ACCOUNT: &str = "show-in-account";
    /// Opens an account's settings.
    pub const ACCOUNT_SETTINGS: &str = "account-settings";
    /// Adds an account.
    pub const ADD_ACCOUNT: &str = "add-account";
}

/// A line of a folder pane menu. A line is drawn between two groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneLine {
    /// Its group.
    pub group: usize,
    /// A command's id, or one of [`pane`].
    pub id: &'static str,
    /// What it is called now.
    pub text: String,
    /// Its keys, or none.
    pub keys: &'static str,
    /// Whether it cannot be taken back.
    pub destructive: bool,
    /// Whether it can be done now: what cannot is shown and rests.
    pub available: bool,
}

impl PaneLine {
    fn new(group: usize, id: &'static str, text: impl Into<String>, keys: &'static str) -> Self {
        Self {
            group,
            id,
            text: text.into(),
            keys,
            destructive: false,
            available: true,
        }
    }

    fn of(group: usize, id: CommandId) -> Self {
        let command = command(id);
        let keys = command.shown_keys();
        Self::new(group, command.id.id(), command.name, keys)
    }

    fn when(self, available: bool) -> Self {
        Self { available, ..self }
    }
}

/// A row of the folder pane, for its menu.
#[derive(Debug)]
pub enum PaneRow<'a> {
    /// All inboxes, with their unread messages.
    AllInboxes(u32),
    /// Flagged or Drafts: they only open.
    Gathered,
    /// A folder among the favourites.
    Favourite(FavouriteRow),
    /// A folder in its account.
    Folder(&'a Situation),
    /// A label, with its unread messages.
    Label(u32),
    /// An account.
    Account(AccountRow),
    /// The space under the rows, with the account a new folder would be in.
    Space(Option<&'a str>),
}

/// A folder among the favourites.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FavouriteRow {
    /// Its unread messages.
    pub unread: u32,
    /// It is the first folder there.
    pub first: bool,
    /// It is the last one.
    pub last: bool,
}

/// An account in the folder pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // Independent facts, each about one line of the menu.
pub struct AccountRow {
    /// Its folders are shown.
    pub expanded: bool,
    /// Something in them is unread.
    pub unread: bool,
    /// Its folders are known, so one can be added.
    pub has_folders: bool,
    /// It has to sign in again.
    pub needs_sign_in: bool,
    /// It is the first one.
    pub first: bool,
    /// It is the last one.
    pub last: bool,
}

/// The menu of a row of the folder pane (`docs/DESIGN.md` §3.12 and §3.24). `offered` says which
/// commands the interface has.
#[must_use]
pub fn pane_menu(row: &PaneRow<'_>, offered: impl Fn(CommandId) -> bool) -> Vec<PaneLine> {
    use CommandId as C;
    let open = || PaneLine::new(0, pane::OPEN, "Open", "Enter");
    let new_folder = |text: String| PaneLine {
        text,
        ..PaneLine::of(0, C::NewFolder)
    };
    let move_up =
        |group, first: bool| PaneLine::new(group, pane::MOVE_UP, "Move up", "Alt+Up").when(!first);
    let move_down = |group, last: bool| {
        PaneLine::new(group, pane::MOVE_DOWN, "Move down", "Alt+Down").when(!last)
    };
    match *row {
        PaneRow::AllInboxes(unread) => {
            vec![open(), PaneLine::of(0, C::MarkAllRead).when(unread > 0)]
        }
        PaneRow::Gathered => vec![open()],
        PaneRow::Favourite(row) => vec![
            open(),
            PaneLine::of(0, C::MarkAllRead).when(row.unread > 0),
            move_up(1, row.first),
            move_down(1, row.last),
            PaneLine::new(2, pane::SHOW_IN_ACCOUNT, "Show in its account", ""),
            PaneLine::of(2, C::RemoveFavourite),
        ],
        PaneRow::Folder(now) => {
            let lines = folder_menu(now, offered).into_iter().map(|line| PaneLine {
                destructive: line.destructive,
                ..PaneLine::new(line.group, line.command.id(), line.text, line.keys)
            });
            std::iter::once(open()).chain(lines).collect()
        }
        PaneRow::Label(unread) => vec![
            open(),
            PaneLine::of(0, C::MarkAllRead).when(unread > 0),
            PaneLine::new(1, pane::ACCOUNT_SETTINGS, "Account settings…", ""),
        ],
        PaneRow::Account(account) => vec![
            if account.expanded {
                PaneLine::new(0, pane::COLLAPSE, "Collapse", "Left")
            } else {
                PaneLine::new(0, pane::EXPAND, "Expand", "Right")
            },
            PaneLine::of(0, C::MarkAllRead).when(account.unread),
            new_folder("New folder…".to_owned()).when(account.has_folders),
            PaneLine::new(1, pane::AUTOMATIC_REPLIES, "Automatic replies…", ""),
            PaneLine::new(1, pane::SIGN_IN_AGAIN, "Sign in again", "").when(account.needs_sign_in),
            move_up(2, account.first),
            move_down(2, account.last),
            PaneLine::new(3, pane::ACCOUNT_SETTINGS, "Account settings…", ""),
        ],
        PaneRow::Space(account) => account
            .map(|name| new_folder(format!("New folder in {name}…")))
            .into_iter()
            .chain([PaneLine::new(0, pane::ADD_ACCOUNT, "Add an account", "")])
            .collect(),
    }
}

/// Whether what is selected can be dropped on a folder: one of its own account that it is not all in
/// already. Nothing is put in Snoozed (`snoozed`) by hand.
#[must_use]
pub fn takes_drop(
    selected: &SelectionFacts,
    folder: FolderId,
    account: AccountId,
    snoozed: Option<FolderId>,
) -> bool {
    selected.messages > 0
        && selected.account == Some(account)
        && selected.folder != Some(folder)
        && snoozed != Some(folder)
}

/// Whether what is selected can be dropped on a label of `account`: not when all of it has the label and nothing `leaves` where it is.
#[must_use]
pub fn takes_label(
    selected: &SelectionFacts,
    label: &CategoryName,
    account: AccountId,
    leaves: bool,
) -> bool {
    let has = selected
        .categories
        .iter()
        .find(|(name, _)| name.key() == label.key())
        .map_or(0, |(_, messages)| *messages);
    selected.messages > 0
        && selected.account == Some(account)
        && (leaves || has < selected.messages)
}

/// Which way "always for this sender" and the menu's Focused or Other line go.
#[must_use]
pub fn focus_of(id: CommandId) -> Option<Classification> {
    match id {
        CommandId::MoveToOther => Some(Classification::Other),
        CommandId::MoveToFocused => Some(Classification::Focused),
        _ => None,
    }
}

/// A line of the shortcut list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    /// What it does.
    pub name: &'static str,
    /// The keys.
    pub keys: &'static str,
}

/// The keys of the shortcut list, in its order. What has no key of its own, or shares its line, is
/// not in it.
#[must_use]
pub fn shortcuts() -> Vec<(Group, Vec<Shortcut>)> {
    shortcuts_on(Keyboard::OWN)
}

/// The same on that system. What has no key there is not in it.
#[must_use]
pub fn shortcuts_on(keyboard: Keyboard) -> Vec<(Group, Vec<Shortcut>)> {
    use CommandId as C;
    let named = |id: CommandId, name: &'static str| Shortcut {
        name,
        keys: command(id).first_on(keyboard),
    };
    let own = |ids: &[CommandId]| -> Vec<Shortcut> {
        ids.iter()
            .map(|&id| named(id, command(id).name.trim_start_matches("Go to ")))
            .collect()
    };
    let keys = |name, keys| Shortcut { name, keys };
    // What is no command has its keys here, and others on a Mac.
    let or = |name, everywhere, mac| match keyboard {
        Keyboard::Mac => keys(name, mac),
        _ => keys(name, everywhere),
    };
    let mut groups = vec![
        (Group::Messages, {
            let mut lines = own(&[C::Archive, C::Delete, C::DeleteForever, C::Move, C::Snooze]);
            lines.push(named(C::ToggleFlag, "Flag or clear the flag"));
            lines.extend(own(&[C::MarkRead, C::MarkUnread, C::Undo, C::OpenWindow]));
            lines
        }),
        (
            Group::Writing,
            own(&[
                C::NewMail,
                C::NewEvent,
                C::NewContact,
                C::Reply,
                C::ReplyAll,
                C::Forward,
            ]),
        ),
        (Group::GoTo, {
            let mut lines = own(&[C::Search, C::GoToInbox]);
            lines.push(named(C::GoToFolder, "Folder…"));
            lines.extend(own(&[
                C::NextMessage,
                C::PreviousMessage,
                C::NextTab,
                C::NextPane,
                C::ShowMail,
                C::ShowCalendar,
                C::ShowContacts,
            ]));
            // From a message that stands in the list's place.
            lines.push(or("Back to the list", "Alt+Left", "Ctrl+["));
            lines
        }),
        (
            Group::Folders,
            vec![
                named(C::NewFolder, "New folder"),
                named(C::RenameFolder, "Rename"),
                or("Delete", "Delete", "Backspace"),
            ],
        ),
        (
            Group::Selecting,
            vec![
                keys("Add the next one", "Shift+Down"),
                or("This one on or off", "Ctrl+Space", "Ctrl+Return"),
                keys("All", "Ctrl+A"),
                keys("Open a conversation", "Right"),
                or("Menu", "Shift+F10", "Meta+Return"),
            ],
        ),
        (Group::Window, {
            let mut lines = own(&[
                C::MainMenu,
                C::CommandPalette,
                C::ToggleFolders,
                C::ToggleReadingPane,
                C::SyncNow,
            ]);
            lines.push(keys("Zoom in or out", "Ctrl++ / Ctrl+-"));
            lines.push(named(C::OpenSettings, "Settings"));
            lines.push(named(C::Shortcuts, "This list"));
            lines
        }),
    ];
    groups.extend(KeyPlace::ALL.map(|place| {
        let lines = place_keys(place).map(|one| keys(one.name, one.first_on(keyboard)));
        (place.group(), lines.collect())
    }));
    for (group, lines) in &mut groups {
        lines.retain(|line| !line.keys.is_empty());
        if keyboard == Keyboard::Windows && *group == Group::Window {
            lines.extend([
                keys("Close", "Alt+F4"),
                keys("Window menu", "Alt+Space"),
                keys("Snap layouts", "Win+Z"),
            ]);
        }
    }
    groups
}

/// `groups` with the keys of `place` first, for whoever looks at the list there.
#[must_use]
pub fn with_first(
    mut groups: Vec<(Group, Vec<Shortcut>)>,
    place: Option<KeyPlace>,
) -> Vec<(Group, Vec<Shortcut>)> {
    // The others stay in their order.
    groups.sort_by_key(|(group, _)| place.is_none() || group.place() != place);
    groups
}

/// Whether the window of a single message has this command: what is done with a message, how large it
/// is drawn, and the two lists of what can be done. The rest is about the main window.
#[must_use]
pub fn in_message_window(id: CommandId) -> bool {
    use CommandId as C;
    match id {
        // A rule is made over the main window, where its folders are.
        C::OpenWindow | C::MakeRule => false,
        C::Undo
        | C::NewMail
        | C::ZoomIn
        | C::ZoomOut
        | C::ZoomReset
        | C::CommandPalette
        | C::Shortcuts => true,
        id => command(id).on == On::Messages,
    }
}

/// The shortcut list of the window of a single message: the keys that work there.
#[must_use]
pub fn message_window_shortcuts() -> Vec<(Group, Vec<Shortcut>)> {
    message_window_shortcuts_on(Keyboard::OWN)
}

/// The same on that system.
#[must_use]
pub fn message_window_shortcuts_on(keyboard: Keyboard) -> Vec<(Group, Vec<Shortcut>)> {
    let mut groups = shortcuts_on(keyboard);
    groups.retain(|(group, _)| matches!(group, Group::Messages | Group::Writing | Group::Window));
    for (group, lines) in &mut groups {
        lines.retain(|line| {
            let mut owners = COMMANDS
                .iter()
                .filter(|command| command.first_on(keyboard) == line.keys);
            // Zooming in and out share a line.
            owners.clone().next().is_none() || owners.any(|command| in_message_window(command.id))
        });
        if *group == Group::Window {
            let close = Shortcut {
                name: "Close this window",
                keys: "Ctrl+W",
            };
            // Before Windows' own.
            let at = lines.iter().position(|line| line.keys == "Alt+F4");
            lines.insert(at.unwrap_or(lines.len()), close);
        }
    }
    groups
}

/// The shortcuts of `groups` whose name, keys, or other words have `text`; groups without any are
/// left out.
#[must_use]
pub fn find_shortcuts(
    groups: Vec<(Group, Vec<Shortcut>)>,
    text: &str,
) -> Vec<(Group, Vec<Shortcut>)> {
    let wanted = text.trim().to_lowercase();
    let has = |text: &str| text.to_lowercase().contains(&wanted);
    let found = |group: Group, line: &Shortcut| {
        has(line.name)
            || has(line.keys)
            || (Keyboard::OWN == Keyboard::Mac && has(&signs(line.keys)))
            // In a place the same key does something else, of which the command's words say nothing.
            || (group.place().is_none()
                && COMMANDS.iter().any(|command| {
                    command.own_keys().first() == Some(&line.keys)
                        && command.words.iter().any(|word| has(word))
                }))
    };
    groups
        .into_iter()
        .filter_map(|(group, mut lines)| {
            lines.retain(|line| found(group, line));
            (!lines.is_empty()).then_some((group, lines))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use my_mail_model::DraftId;

    use super::Keyboard::{Linux, Mac, Windows};
    use super::*;

    fn folder(role: FolderRole, name: &str) -> FolderFacts {
        FolderFacts {
            id: FolderId::from_raw(1).unwrap(),
            name: FolderName::new(name),
            role,
            in_trash: role == FolderRole::DeletedItems,
            favourite: false,
            unread: 1,
            total: 2,
        }
    }

    fn selected_in(messages: u32, role: FolderRole) -> Situation {
        Situation {
            selection: SelectionFacts {
                messages,
                unread: 0,
                focused: messages,
                ..SelectionFacts::default()
            },
            selected_in: Some(role),
            selected_in_trash: role == FolderRole::DeletedItems,
            tabs: role == FolderRole::Inbox,
            ..Situation::default()
        }
    }

    fn ids(lines: &[MenuLine]) -> Vec<(usize, &'static str)> {
        lines
            .iter()
            .map(|line| (line.group, line.command.id()))
            .collect()
    }

    fn why(id: CommandId, now: &Situation) -> String {
        availability(id, now).unwrap_err().to_string()
    }

    #[test]
    fn every_command_is_named_once_and_every_key_belongs_to_one() {
        let (mut ids, mut keys, mut macs) = (HashSet::new(), HashSet::new(), HashSet::new());
        for (index, one) in COMMANDS.iter().enumerate() {
            for key in one.keys_on(Mac) {
                assert!(macs.insert(key), "{key} on a Mac");
            }
            assert_eq!(one.id as usize, index);
            assert_eq!(command(one.id).id, one.id);
            assert!(ids.insert(one.id.id()), "{}", one.id.id());
            for key in one.keys {
                assert!(keys.insert(key), "{key}");
            }
            assert_eq!(find(one.id.id()).map(|found| found.id), Some(one.id));
        }
        assert!(find("nonsense").is_none());
    }

    #[test]
    fn the_keys_are_the_designs() {
        let design = include_str!("../../../docs/DESIGN.md");
        let start = design.find("### 4.1").unwrap();
        let end = start + design[start..].find("### 4.2").unwrap();
        for command in COMMANDS {
            for key in command.keys {
                assert!(
                    design[start..end].contains(&format!("`{key}`")),
                    "{}: {key}",
                    command.id.id()
                );
            }
        }
    }

    #[test]
    fn a_mac_s_keys_are_the_designs_too() {
        let design = include_str!("../../../docs/DESIGN.md");
        let part = |from: &str, to: &str| {
            let start = design.find(from).unwrap();
            &design[start..start + design[start..].find(to).unwrap()]
        };
        let (table, menu) = (part("### 4.7", "## 5."), part("### 3.46", "### 3.47"));
        for command in COMMANDS {
            let Some(first) = mac::keys(command.id) else {
                continue;
            };
            if command.id == CommandId::PreviousTab {
                // The design writes one of the two.
                assert_eq!(first, ["Meta+Shift+Tab"]);
                continue;
            }
            let own = first.first().map(|keys| signs(keys)).unwrap_or_default();
            assert!(
                table.contains(&own) || menu.contains(&own),
                "{}: {own}",
                command.id.id()
            );
        }
        // The menu bar writes the same keys behind what it shares with the list.
        for id in [
            CommandId::Reply,
            CommandId::Archive,
            CommandId::Move,
            CommandId::SyncNow,
        ] {
            let command = command(id);
            let name = command.name.replace('…', "").to_lowercase();
            let shown = format!("{} {}", name, signs(command.first_on(Mac)));
            let menu = menu.replace('…', "").to_lowercase();
            assert!(menu.contains(&shown.to_lowercase()), "{shown}");
        }
        // Apple's own come first: quit, hide, minimise, the services and the screenshots.
        for command in COMMANDS {
            for keys in command.keys_on(Mac) {
                let taken = [
                    "Ctrl+Q",
                    "Ctrl+H",
                    "Ctrl+M",
                    "Ctrl+Alt+H",
                    "Ctrl+Space",
                    "Ctrl+Shift+Q",
                    "Ctrl+?",
                ];
                assert!(!taken.contains(keys), "{keys}");
            }
        }
    }

    #[test]
    fn each_system_lists_its_own_keys() {
        let find = |keyboard, name: &str| {
            let groups = shortcuts_on(keyboard);
            let mut lines = groups.into_iter().flat_map(|(_, lines)| lines);
            lines.find(|line| line.name == name).map(|line| line.keys)
        };
        for (name, linux, windows, mac) in [
            (
                "Archive",
                Some("Backspace"),
                Some("Backspace"),
                Some("Meta+E"),
            ),
            ("Main menu", Some("F10"), Some("F10"), None),
            ("Snap layouts", None, Some("Win+Z"), None),
            (
                "Back to the list",
                Some("Alt+Left"),
                Some("Alt+Left"),
                Some("Ctrl+["),
            ),
        ] {
            assert_eq!(find(Linux, name), linux, "{name}");
            assert_eq!(find(Windows, name), windows, "{name}");
            assert_eq!(find(Mac, name), mac, "{name}");
        }
        let groups = message_window_shortcuts_on(Windows);
        let window: Vec<&str> = groups[2].1.iter().map(|line| line.name).collect();
        let end = ["Close this window", "Close", "Window menu", "Snap layouts"];
        assert!(window.ends_with(&end), "{window:?}");
    }

    #[test]
    fn without_a_selection_a_message_command_says_so() {
        let now = Situation::default();
        for command in COMMANDS.iter().filter(|command| command.on == On::Messages) {
            assert_eq!(why(command.id, &now), "Select a message first");
        }
        assert_eq!(why(CommandId::Undo, &now), "Nothing to undo yet");
        assert_eq!(why(CommandId::RenameFolder, &now), "Open a folder first");
        assert_eq!(why(CommandId::MarkAllRead, &now), "Open a folder first");
        assert_eq!(why(CommandId::NextTab, &now), "Only in the Inbox");
        assert_eq!(availability(CommandId::SyncNow, &now), Ok(()));
    }

    #[test]
    fn what_no_account_or_window_has_says_why() {
        let now = Situation {
            signed_out: true,
            no_replies: true,
            no_shared_calendars: true,
            no_reading_pane: true,
            ..Situation::default()
        };
        for (id, reason) in [
            (CommandId::SyncNow, "Sign in again first"),
            (CommandId::AutomaticReplies, "Not in any of your accounts"),
            (CommandId::OpenSharedCalendar, "Not in any of your accounts"),
            (CommandId::ToggleReadingPane, "No reading pane here"),
        ] {
            assert_eq!(why(id, &now), reason);
            assert_eq!(availability(id, &Situation::default()), Ok(()));
        }
    }

    #[test]
    fn the_main_menu_is_always_the_same() {
        let lines = main_menu(&Situation::default(), |_| true);
        let sync_now = if Keyboard::OWN == Mac {
            "Ctrl+Meta+K"
        } else {
            "F9"
        };
        let shown: Vec<_> = lines
            .iter()
            .map(|line| (line.group, line.text.as_str(), line.keys, line.icon))
            .collect();
        assert_eq!(
            shown,
            [
                (0, "Sync now", sync_now, "retry"),
                (0, "Command palette…", "Ctrl+K", "command"),
                (1, "Automatic replies…", "", "away"),
                (1, "Import and export…", "", "save"),
                (2, "Settings", "Ctrl+,", "settings"),
                (2, "Keyboard shortcuts", "?", "keyboard"),
                (3, "Check for a new version…", "", "new-version"),
                (3, "About my-mail", "", "info"),
            ]
        );
        assert!(lines.iter().all(|line| line.available && !line.destructive));

        let off = Situation {
            signed_out: true,
            no_replies: true,
            ..Situation::default()
        };
        let rests = main_menu(&off, |_| true);
        assert_eq!(ids(&rests), ids(&lines));
        let off: Vec<_> = rests.iter().filter(|line| !line.available).collect();
        assert_eq!(off.len(), 2);
        assert_eq!(off[0].command, CommandId::SyncNow);
        assert_eq!(off[1].command, CommandId::AutomaticReplies);
        // What the interface does not have leaves no hole in the groups.
        let fewer = main_menu(&Situation::default(), |id| {
            !matches!(id, CommandId::AutomaticReplies | CommandId::ImportExport)
        });
        assert_eq!(ids(&fewer)[2], (1, "open-settings"));
    }

    #[test]
    fn a_draft_of_this_computer_is_opened_and_deleted_and_nothing_else() {
        let drafts = |ids: &[i64]| {
            let ids = ids.iter().map(|id| DraftId::from_raw(*id).unwrap());
            ids.collect::<Vec<_>>()
        };
        let mut now = Situation::default();
        now.selection.drafts_here = drafts(&[4]);
        for command in COMMANDS.iter().filter(|command| command.on == On::Messages) {
            match command.id {
                CommandId::Delete | CommandId::OpenWindow => {
                    assert_eq!(availability(command.id, &now), Ok(()));
                }
                id => assert_eq!(why(id, &now), "Only on this computer"),
            }
        }
        assert_eq!(label(CommandId::Delete, &now), "Delete");
        assert_eq!(ids(&message_menu(&now, |_| true)), [(0, "delete")]);
        assert_eq!(ids(&several_actions(&now, |_| true)), [(0, "delete")]);
        assert_eq!(ids(&more_menu(&now, |_| true)), []);
        now.selection.drafts_here = drafts(&[4, 5]);
        assert_eq!(why(CommandId::OpenWindow, &now), "Select only one message");
        assert_eq!(label(CommandId::Delete, &now), "Delete 2 messages");
        // Beside messages of the server, what is done to those is offered; Delete takes all.
        let mut mixed = selected_in(2, FolderRole::Drafts);
        mixed.selection.drafts_here = drafts(&[4]);
        assert_eq!(selected(&mixed.selection), 3);
        assert_eq!(label(CommandId::Archive, &mixed), "Archive 2 messages");
        assert_eq!(label(CommandId::Delete, &mixed), "Delete 3 messages");
        assert_eq!(availability(CommandId::ToggleFlag, &mixed), Ok(()));
    }

    #[test]
    fn what_does_not_apply_says_why() {
        let mut now = selected_in(2, FolderRole::Inbox);
        assert_eq!(why(CommandId::Reply, &now), "Select only one message");
        // A conversation is answered at its newest message.
        now.one_to_answer = true;
        assert_eq!(availability(CommandId::Reply, &now), Ok(()));
        assert_eq!(why(CommandId::SaveAs, &now), "Select only one message");
        assert_eq!(availability(CommandId::MakeRule, &now), Ok(()));
        now.one_to_answer = false;
        assert_eq!(why(CommandId::MakeRule, &now), "Select only one message");
        for (role, place) in [
            (FolderRole::JunkEmail, "Not from Junk Email"),
            (FolderRole::Drafts, "Not from Drafts"),
            (FolderRole::SentItems, "Not from Sent Items"),
        ] {
            assert_eq!(why(CommandId::MakeRule, &selected_in(1, role)), place);
        }
        assert_eq!(
            why(CommandId::Forward, &selected_in(1, FolderRole::Drafts)),
            "Not from Drafts"
        );
        assert_eq!(
            why(CommandId::BlockPictures, &now),
            "Select only one message"
        );
        assert_eq!(
            why(CommandId::AcceptInvitation, &now),
            "Select only one message"
        );
        assert_eq!(why(CommandId::MarkRead, &now), "Already read");
        assert_eq!(availability(CommandId::MarkUnread, &now), Ok(()));
        assert_eq!(why(CommandId::MoveToFocused, &now), "Already in Focused");
        assert_eq!(availability(CommandId::MoveToOther, &now), Ok(()));
        now.not_sorted = true;
        for id in [CommandId::MoveToOther, CommandId::MoveToFocused] {
            assert_eq!(availability(id, &now), Err(Unavailable::NoTabs));
        }
        assert_eq!(
            availability(CommandId::NextTab, &now),
            Ok(()),
            "the list has them"
        );
        now.not_sorted = false;
        assert_eq!(why(CommandId::MoveToInbox, &now), "Already in Inbox");
        assert_eq!(why(CommandId::NotJunk, &now), "Not in Junk Email");
        assert_eq!(why(CommandId::Unsnooze, &now), "Not snoozed");
        now.selection.unread = 2;
        assert_eq!(why(CommandId::MarkUnread, &now), "Already unread");
        now.read_soon = true;
        assert_eq!(availability(CommandId::MarkUnread, &now), Ok(()));
        now.read_soon = false;
        now.selection.messages = 1;
        assert_eq!(
            why(CommandId::BlockPictures, &now),
            "Pictures are blocked already"
        );
        assert_eq!(why(CommandId::DeclineInvitation, &now), "Not an invitation");
        assert_eq!(why(CommandId::ProposeTime, &now), "Not an invitation");
        now.invitation = true;
        assert_eq!(why(CommandId::ProposeTime, &now), "Not for this meeting");
        now.takes_proposals = true;
        now.pictures_allowed = true;
        now.can_undo = true;
        for id in [
            CommandId::AcceptInvitation,
            CommandId::ProposeTime,
            CommandId::BlockPictures,
            CommandId::Undo,
            CommandId::Reply,
        ] {
            assert_eq!(availability(id, &now), Ok(()));
        }
        assert_eq!(
            why(CommandId::Snooze, &selected_in(1, FolderRole::DeletedItems)),
            "Not from Deleted Items"
        );
        assert_eq!(
            why(CommandId::Junk, &selected_in(1, FolderRole::SentItems)),
            "Not from Sent Items"
        );
        assert_eq!(
            why(CommandId::Archive, &selected_in(1, FolderRole::Archive)),
            "Already in Archive"
        );
    }

    #[test]
    fn a_folder_every_mailbox_has_stays() {
        let mut now = Situation {
            folder: Some(folder(FolderRole::Inbox, "Inbox")),
            list: Some(ListScope::AllInboxes),
            ..Situation::default()
        };
        assert_eq!(why(CommandId::RenameFolder, &now), "Inbox keeps its name");
        assert_eq!(
            why(CommandId::DeleteFolder, &now),
            "Inbox cannot be deleted"
        );
        assert_eq!(
            why(CommandId::RemoveFavourite, &now),
            "Already not in Favourites"
        );
        assert_eq!(availability(CommandId::MarkAllRead, &now), Ok(()));
        let mut own = folder(FolderRole::Regular, "Projects");
        own.favourite = true;
        own.total = 0;
        own.unread = 0;
        now.folder = Some(own);
        assert_eq!(availability(CommandId::RenameFolder, &now), Ok(()));
        assert_eq!(why(CommandId::EmptyFolder, &now), "The folder is empty");
        assert_eq!(why(CommandId::MarkAllRead, &now), "Already read");
        assert_eq!(why(CommandId::AddFavourite, &now), "Already in Favourites");
        // A favourite like All inboxes.
        now.folder = None;
        assert_eq!(why(CommandId::MarkAllRead, &now), "Already read");
        now.list_unread = 3;
        assert_eq!(availability(CommandId::MarkAllRead, &now), Ok(()));
    }

    #[test]
    fn the_menus_are_the_boards() {
        let all = |_| true;
        let one = message_menu(&selected_in(1, FolderRole::Inbox), all);
        assert_eq!(
            ids(&one),
            [
                (0, "reply"),
                (0, "reply-all"),
                (0, "forward"),
                (1, "archive"),
                (1, "delete"),
                (1, "move"),
                (1, "snooze"),
                (2, "mark-unread"),
                (2, "toggle-flag"),
                (2, "flag-date"),
                (2, "categories"),
                (3, "move-to-other"),
                (3, "junk"),
                (3, "make-rule"),
            ]
        );
        assert_eq!(
            (one[3].text.as_str(), one[3].keys),
            ("Archive", command(CommandId::Archive).shown_keys())
        );
        // What the interface does not have leaves no hole in the groups.
        let without = message_menu(&selected_in(1, FolderRole::Inbox), |id| {
            command(id).group != Group::Writing
        });
        assert_eq!(ids(&without)[0], (0, "archive"));

        let several = message_menu(&selected_in(12, FolderRole::Inbox), all);
        assert_eq!(several[0].text, "Archive 12 messages");
        assert_eq!(several[1].text, "Delete 12 messages");
        let buttons = several_actions(&selected_in(12, FolderRole::Inbox), all);
        assert_eq!(buttons[0].text, "Archive");
        assert_eq!(buttons.last().unwrap().command, CommandId::Junk);

        let deleted = message_menu(&selected_in(1, FolderRole::DeletedItems), all);
        assert_eq!(ids(&deleted)[0], (0, "move-to-inbox"));
        let last = deleted.last().unwrap();
        assert_eq!(
            (last.text.as_str(), last.destructive),
            ("Delete permanently…", true)
        );
        let junk = message_menu(&selected_in(1, FolderRole::JunkEmail), all);
        assert_eq!(ids(&junk)[..2], [(0, "not-junk"), (0, "delete")]);
        assert!(!junk[1].destructive && junk.last().unwrap().destructive);
        let archive = message_menu(&selected_in(1, FolderRole::Archive), all);
        assert_eq!(ids(&archive)[0], (0, "move-to-inbox"));

        let more = more_menu(&selected_in(1, FolderRole::Inbox), all);
        assert_eq!(
            ids(&more),
            [
                (0, "categories"),
                (0, "flag-date"),
                (1, "move-to-other"),
                (1, "junk"),
                (2, "save-as"),
                (2, "view-source")
            ]
        );
    }

    #[test]
    fn every_row_of_the_folder_pane_has_its_menu() {
        let menu = |row: PaneRow<'_>| pane_menu(&row, |_| true);
        let ids = |lines: &[PaneLine]| -> Vec<(usize, &'static str, bool)> {
            let line = |line: &PaneLine| (line.group, line.id, line.available);
            lines.iter().map(line).collect()
        };
        assert_eq!(
            ids(&menu(PaneRow::AllInboxes(3))),
            [(0, "open", true), (0, "mark-all-read", true)]
        );
        assert_eq!(ids(&menu(PaneRow::Gathered)), [(0, "open", true)]);
        assert_eq!(
            ids(&menu(PaneRow::Favourite(FavouriteRow {
                first: true,
                ..FavouriteRow::default()
            }))),
            [
                (0, "open", true),
                (0, "mark-all-read", false),
                (1, "move-up", false),
                (1, "move-down", true),
                (2, "show-in-account", true),
                (2, "remove-favourite", true)
            ]
        );
        let last = menu(PaneRow::Favourite(FavouriteRow {
            unread: 2,
            first: false,
            last: true,
        }));
        let can: Vec<bool> = last.iter().map(|line| line.available).collect();
        assert_eq!(can, [true, true, true, false, true, true]);
        let now = Situation {
            folder: Some(folder(FolderRole::JunkEmail, "Junk Email")),
            ..Situation::default()
        };
        let junk = menu(PaneRow::Folder(&now));
        assert_eq!(junk[0].id, "open");
        let empty = junk.iter().find(|line| line.id == "empty-folder").unwrap();
        assert!(empty.destructive);
        let account = AccountRow {
            has_folders: true,
            unread: true,
            first: true,
            ..AccountRow::default()
        };
        assert_eq!(
            ids(&menu(PaneRow::Account(account))),
            [
                (0, "expand", true),
                (0, "mark-all-read", true),
                (0, "new-folder", true),
                (1, "automatic-replies", true),
                (1, "sign-in-again", false),
                (2, "move-up", false),
                (2, "move-down", true),
                (3, "account-settings", true)
            ]
        );
        let open = AccountRow {
            expanded: true,
            needs_sign_in: true,
            last: true,
            ..AccountRow::default()
        };
        assert_eq!(
            ids(&menu(PaneRow::Account(open))),
            [
                (0, "collapse", true),
                (0, "mark-all-read", false),
                (0, "new-folder", false),
                (1, "automatic-replies", true),
                (1, "sign-in-again", true),
                (2, "move-up", true),
                (2, "move-down", false),
                (3, "account-settings", true)
            ]
        );
        let space = menu(PaneRow::Space(Some("Work")));
        assert_eq!(space[0].text, "New folder in Work…");
        assert_eq!(space[0].keys, command(CommandId::NewFolder).shown_keys());
        assert_eq!(ids(&menu(PaneRow::Space(None))), [(0, "add-account", true)]);
    }

    #[test]
    fn labels_have_their_own_words_and_menu() {
        let mut now = selected_in(2, FolderRole::Inbox);
        assert_eq!(label(CommandId::Categories, &now), "Categories…");
        assert_eq!(why(CommandId::RemoveLabel, &now), "Open a folder first");
        let has = |now: &Situation| {
            let menu = message_menu(now, |_| true);
            menu.iter()
                .any(|line| line.command == CommandId::RemoveLabel)
        };
        assert!(!has(&now), "nothing in the menu stands for nothing");
        now.labels = true;
        now.in_label = true;
        assert_eq!(label(CommandId::Categories, &now), "Labels…");
        assert_eq!(label(CommandId::ManageCategories, &now), "Manage labels…");
        assert!(has(&now));
        assert_eq!(availability(CommandId::RemoveLabel, &now), Ok(()));

        let lines = |unread| -> Vec<(usize, String, bool)> {
            pane_menu(&PaneRow::Label(unread), |_| true)
                .into_iter()
                .map(|line| (line.group, line.text, line.available))
                .collect()
        };
        let menu = |read| {
            [
                (0, "Open".to_owned(), true),
                (0, "Mark all as read".to_owned(), read),
                (1, "Account settings…".to_owned(), true),
            ]
        };
        assert_eq!(lines(0), menu(false));
        assert_eq!(lines(3), menu(true));
    }

    #[test]
    fn a_label_takes_what_would_change() {
        let account: AccountId = "00000000-0000-4000-8000-000000000001".parse().unwrap();
        let other: AccountId = "00000000-0000-4000-8000-000000000002".parse().unwrap();
        let name = |text| CategoryName::new(text).unwrap();
        let facts = |messages, have| SelectionFacts {
            messages,
            account: Some(account),
            categories: vec![(name("travel"), have)],
            ..SelectionFacts::default()
        };
        let takes =
            |facts: &SelectionFacts, of, leaves| takes_label(facts, &name("Travel"), of, leaves);
        assert!(takes(&facts(2, 1), account, false));
        assert!(!takes(&facts(2, 2), account, false), "all have it");
        assert!(
            takes(&facts(2, 2), account, true),
            "they leave where they are"
        );
        assert!(!takes(&facts(2, 0), other, true));
        assert!(!takes(&facts(0, 0), account, true));
    }

    #[test]
    fn a_folder_takes_only_what_can_go_there() {
        let (account, other) = (AccountId::random(), AccountId::random());
        let (inbox, target) = (
            FolderId::from_raw(1).unwrap(),
            FolderId::from_raw(2).unwrap(),
        );
        let selected = SelectionFacts {
            messages: 2,
            account: Some(account),
            folder: Some(inbox),
            ..SelectionFacts::default()
        };
        assert!(takes_drop(&selected, target, account, None));
        assert!(
            !takes_drop(&selected, inbox, account, None),
            "they are there"
        );
        assert!(!takes_drop(&selected, target, other, None));
        assert!(!takes_drop(&selected, target, account, Some(target)));
        assert!(!takes_drop(
            &SelectionFacts::default(),
            target,
            account,
            None
        ));
    }

    #[test]
    fn a_folders_menu_has_what_applies_to_it() {
        let menu = |folder| {
            folder_menu(
                &Situation {
                    folder: Some(folder),
                    ..Situation::default()
                },
                |_| true,
            )
        };
        let own = menu(folder(FolderRole::Regular, "Projects"));
        assert_eq!(
            ids(&own),
            [
                (0, "new-folder-inside"),
                (0, "rename-folder"),
                (0, "delete-folder"),
                (1, "mark-all-read"),
                (1, "empty-folder"),
                (2, "add-favourite")
            ]
        );
        assert_eq!((own[1].text.as_str(), own[1].keys), ("Rename", "F2"));
        assert_eq!(
            (own[4].text.as_str(), own[4].destructive),
            ("Empty folder", false)
        );
        let junk = menu(folder(FolderRole::JunkEmail, "Junk Email"));
        assert_eq!(
            (junk[2].text.as_str(), junk[2].destructive),
            ("Empty Junk Email…", true)
        );
        let mut inside = folder(FolderRole::Regular, "Old");
        inside.in_trash = true;
        assert_eq!(menu(inside)[2].text, "Delete folder permanently…");
    }

    #[test]
    fn labels_say_what_happens() {
        let mut now = selected_in(2, FolderRole::Inbox);
        now.selection.flagged = 1;
        assert!(flags(&now));
        assert_eq!(label(CommandId::ToggleFlag, &now), "Flag");
        now.selection.flagged = 2;
        assert_eq!(label(CommandId::ToggleFlag, &now), "Clear flag");
        now.selection.snoozed = 1;
        assert_eq!(label(CommandId::Snooze, &now), "Change the time…");
        assert_eq!(
            focus_of(CommandId::MoveToOther),
            Some(Classification::Other)
        );
        assert_eq!(
            focus_of(CommandId::MoveToFocused),
            Some(Classification::Focused)
        );
        assert_eq!(focus_of(CommandId::Move), None);
    }

    #[test]
    fn the_shortcut_list_is_the_boards_and_can_be_searched() {
        let all = shortcuts_on(Linux);
        let titles: Vec<_> = all
            .iter()
            .map(|(group, _)| (group.title(), group.column()))
            .collect();
        assert_eq!(
            titles,
            [
                ("Messages", 0),
                ("Writing", 0),
                ("Go to", 1),
                ("Folders", 1),
                ("Selecting", 2),
                ("Window", 2),
                ("Calendar", 2),
                ("Contacts", 0),
                ("Rules", 1)
            ]
        );
        assert!(
            all.iter()
                .flat_map(|(_, lines)| lines)
                .all(|line| !line.keys.is_empty())
        );
        let names = |text: &str| -> Vec<&str> {
            find_shortcuts(shortcuts(), text)
                .iter()
                .flat_map(|(_, lines)| lines.iter().map(|line| line.name))
                .collect()
        };
        if Keyboard::OWN == Mac {
            let groups = find_shortcuts(shortcuts(), "⌃E");
            assert_eq!(groups[0].1[0].name, "Archive");
        } else {
            assert_eq!(names("backsp"), ["Archive"]);
        }
        assert_eq!(names(" REPLY"), ["Reply", "Reply all"]);
        assert!(names("spam").is_empty(), "junk has no keys");
        assert!(names("trash").contains(&"Delete"));
        assert_eq!(find_shortcuts(shortcuts(), "").len(), 9);
        // Ctrl+N is New mail's too, and that one's words find only it.
        assert_eq!(names("compose"), ["New mail"]);
        assert_eq!(names("work week"), ["Work week"]);
        assert_eq!(find_shortcuts(shortcuts(), "xyz"), []);
    }

    #[test]
    fn the_present_place_comes_first() {
        let order = |place| -> Vec<Group> {
            let groups = with_first(shortcuts_on(Linux), place);
            groups.into_iter().map(|(group, _)| group).collect()
        };
        let all = order(None);
        assert_eq!(all[0], Group::Messages);
        for place in KeyPlace::ALL {
            let here = order(Some(place));
            assert_eq!(here[0], place.group());
            let rest: Vec<_> = all.iter().filter(|group| **group != here[0]).collect();
            assert_eq!(here[1..].iter().collect::<Vec<_>>(), rest, "{place:?}");
        }
    }

    #[test]
    fn a_message_window_lists_the_keys_that_work_there_and_no_others() {
        let groups = message_window_shortcuts_on(Linux);
        let titles: Vec<_> = groups.iter().map(|(group, _)| group.title()).collect();
        assert_eq!(titles, ["Messages", "Writing", "Window"]);
        let listed: Vec<&str> = groups
            .iter()
            .flat_map(|(_, lines)| lines.iter().map(|line| line.keys))
            .collect();
        for command in COMMANDS {
            let Some(keys) = command.keys_on(Linux).first() else {
                continue;
            };
            let zoom = matches!(
                command.id,
                CommandId::ZoomIn | CommandId::ZoomOut | CommandId::ZoomReset
            );
            assert_eq!(
                listed.contains(keys),
                in_message_window(command.id) && !zoom,
                "{:?}",
                command.id
            );
        }
        assert!(listed.contains(&"Ctrl++ / Ctrl+-") && listed.contains(&"Ctrl+W"));
        assert_eq!(find_shortcuts(groups, "close").len(), 1);
    }
}
