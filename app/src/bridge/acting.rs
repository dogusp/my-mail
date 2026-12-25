//! What the actions of the interface go by (ARCHITECTURE §9.6): what is selected and what is known
//! about it, the open list, the folders of the pane, and what the core told of the undo history, the
//! categories and the changes on their way.
//!
//! The menus, the pickers, the palette and the shortcuts all ask this one value, so they never
//! disagree. It is plain Rust, tested without Qt; the bridge's objects all live on Qt's thread and
//! share the one of that thread ([`with`]). The objects write what is theirs into it at once, before
//! they tell each other, so that a key pressed right after a click already means what was clicked.

use std::cell::RefCell;
use std::path::PathBuf;

use my_mail_core::commands::{
    CommandId, FolderFacts, KeyPlace, Situation, takes_drop, takes_label,
};
use my_mail_core::palette::{Places, Recents, SettingPlace};
use my_mail_core::{
    AccountId, AccountSummary, ActionEvent, Category, Event, FlagChange, FolderId, FolderRole,
    HistoryStep, ListScope, MailAction, MailEvent, MessageId, ReadingTarget, Selection,
    SelectionFacts,
};

use super::folders_view::Key;
use super::mail_data::MailData;
use super::reading_room::Place;

/// What is selected in the list, as the list tells it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // one flag per thing the bar shows
pub(crate) struct Choice {
    /// What a command acts on; `None` when nothing is selected, or while it is not known yet what a
    /// range holds.
    pub(crate) selection: Option<Selection>,
    /// Messages are being selected one by one: the bar and the boxes show.
    pub(crate) selecting: bool,
    /// All of the list is selected.
    pub(crate) everything: bool,
    /// What the rows themselves say about the selection, until the core has answered.
    pub(crate) known: SelectionFacts,
    /// How many messages the list holds, when that is known.
    pub(crate) total: Option<u32>,
}

/// A row of the folder pane, for the menus and for dropping messages on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PaneRow {
    pub(crate) key: Key,
    pub(crate) account: Option<AccountId>,
    pub(crate) expanded: bool,
    pub(crate) needs_sign_in: bool,
}

/// The open list, as far as it decides what can be done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct OpenList {
    pub(crate) scope: Option<ListScope>,
    pub(crate) unread: u32,
    /// It has Focused and Other.
    pub(crate) tabs: bool,
}

/// A message that is a file and has a window.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct OpenFile {
    pub(crate) message: MessageId,
    pub(crate) path: PathBuf,
    /// The file's name.
    pub(crate) name: String,
}

impl std::fmt::Debug for OpenFile {
    /// Without the names, which are the user's.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("OpenFile").field(&self.message).finish()
    }
}

#[derive(Debug, Default)]
#[allow(clippy::struct_excessive_bools)] // one flag per thing that is on screen or not
pub(crate) struct Acting {
    pub(crate) data: MailData,
    choice: Choice,
    /// What the list has selected, while something else is read in its place.
    behind: Option<Choice>,
    /// What is known about the selection: what the rows say, then what the core answers.
    facts: SelectionFacts,
    /// The number of the last question about it.
    request: u64,
    /// The number of the last folder or category that was asked for.
    asked: u64,
    pub(crate) list: OpenList,
    /// The agenda stands in the place of the list: nothing in it is acted on.
    pub(crate) agenda: bool,
    /// The contacts do, and some keys mean something else in them.
    pub(crate) contacts: bool,
    /// The window of a single message is in front: its message is acted on.
    pub(crate) in_window: bool,
    /// The messages that are files and have a window.
    pub(crate) files: Vec<OpenFile>,
    /// What stands beside the folders when the agenda does not. The messages of the outbox have actions of
    /// their own, and over the results the list's tabs are not on screen.
    pub(crate) place: Place,
    /// What is read.
    pub(crate) reading: Option<ReadingTarget>,
    /// It has a message that nobody was told of yet that it was seen, and that will count as read then.
    pub(crate) unseen: bool,
    /// What the user kept unread before it counted as read. It stays so until it is opened again.
    kept_unread: Vec<ReadingTarget>,
    /// The newest message of what was shown last, and what that was.
    pub(crate) newest: Option<(ReadingTarget, MessageId)>,
    /// There is no reading pane beside the list: a message is opened in the list's place.
    pub(crate) in_place: bool,
    /// The window has room for one pane only.
    pub(crate) one_pane: bool,
    /// The message shown is an invitation that can be answered.
    pub(crate) invitation: bool,
    /// Another time can be proposed for it.
    pub(crate) takes_proposals: bool,
    /// Whose pictures of the message shown always load, by name.
    pub(crate) allowed_senders: Vec<String>,
    pub(crate) history: Option<HistoryStep>,
    /// A toast offers an undo of its own: an account that was removed.
    pub(crate) toast_undo: bool,
    pub(crate) recents: Recents,
    pub(crate) settings: Vec<SettingPlace>,
    /// Whose folders the rule editor lets one choose from.
    pub(crate) chooses_for: Option<AccountId>,
    /// The rows of the folder pane.
    pub(crate) pane: Vec<PaneRow>,
    /// The first row of the list that is held, and what the quick actions ask of it and each after it.
    pub(crate) rows: (usize, Vec<RowMarks>),
}

/// What the quick actions of a row go by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct RowMarks {
    pub(crate) flagged: bool,
    /// It is a draft that only this computer has.
    pub(crate) here: bool,
}

/// What is read, as the commands take it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Read {
    /// What the list has selected.
    Selected,
    /// Another message in its place: a search result, or that of a window of its own.
    Message(MessageId),
    /// The chosen search result, with what its row says of it.
    Result(MessageId, SelectionFacts),
    /// None of the results.
    Nothing,
}

thread_local! {
    static ACTING: RefCell<Acting> = RefCell::new(Acting::default());
}

/// Reads or changes the state. `f` must not call back into the bridge.
pub(crate) fn with<R>(f: impl FnOnce(&mut Acting) -> R) -> R {
    ACTING.with(|acting| f(&mut acting.borrow_mut()))
}

/// What can be done with a message that is a file, by its command. Copying it into a folder has the place of moving, whose
/// name would not be true ([`super::commands_view::ready`]).
fn for_files(id: CommandId) -> bool {
    use CommandId as C;
    matches!(
        id,
        C::Reply
            | C::ReplyAll
            | C::Forward
            | C::SaveAs
            | C::ViewSource
            | C::NewMail
            | C::Undo
            | C::ZoomIn
            | C::ZoomOut
            | C::ZoomReset
            | C::CommandPalette
            | C::Shortcuts
    )
}

impl Acting {
    /// Takes in an event of the core; false when it says nothing of this.
    pub(crate) fn apply(&mut self, event: &Event) -> bool {
        if self.data.apply(event) {
            return true;
        }
        let Event::Mail(MailEvent::Did(event)) = event else {
            return false;
        };
        match event {
            // An answer about what is not selected any more says nothing.
            ActionEvent::Selection { request, facts } if *request == self.request => {
                self.facts.clone_from(facts);
            }
            ActionEvent::History(history) => self.history.clone_from(&history.newest),
            _ => return false,
        }
        true
    }

    /// The list has something else selected; the number to ask the core about it with.
    pub(crate) fn choose(&mut self, choice: Choice) -> u64 {
        if let Some(behind) = &mut self.behind {
            // A search stands over the list: what is read there is acted on.
            *behind = choice;
            // No question has this number, so its answer is dropped.
            return u64::MAX;
        }
        let same = choice.selection == self.choice.selection;
        // What was heard last about it stays, so that mail that came in since is not touched. An answer that is
        // on its way is still about it.
        if !same {
            self.facts.clone_from(&choice.known);
            self.request += 1;
        }
        self.choice = choice;
        self.request
    }

    /// What is read may stand in the place of the list's selection. The number to ask the core
    /// about it with.
    pub(crate) fn choose_instead(&mut self, read: Read) -> Option<u64> {
        let list = self.behind.take();
        let message = match read {
            Read::Selected => return Some(self.choose(list?)),
            Read::Nothing => None,
            Read::Message(message) => {
                let known = SelectionFacts {
                    messages: 1,
                    ..SelectionFacts::default()
                };
                Some((message, known))
            }
            Read::Result(message, known) => Some((message, known)),
        };
        let list = list.unwrap_or_else(|| self.choice.clone());
        let choice = message.map_or_else(Choice::default, |(message, known)| Choice {
            selection: Some(Selection::Messages(vec![message])),
            known,
            ..Choice::default()
        });
        let request = self.choose(choice);
        self.behind = Some(list);
        Some(request)
    }

    /// A number for a request about a folder or a category: whoever gave it hears the answer.
    pub(crate) fn ask(&mut self) -> u64 {
        self.asked += 1;
        self.asked
    }

    pub(crate) fn choice(&self) -> &Choice {
        &self.choice
    }

    pub(crate) fn facts(&self) -> &SelectionFacts {
        &self.facts
    }

    /// What a command acts on, with the newest message it may touch.
    pub(crate) fn selection(&self) -> Option<Selection> {
        let heard = self.facts.up_to;
        let mut selection = self.choice.selection.clone()?;
        if let Selection::Rows { up_to, .. } | Selection::AllBut { up_to, .. } = &mut selection {
            *up_to = heard;
        }
        Some(selection)
    }

    /// Something was done to the selection: what the core says about it from before that is not heard any
    /// more. The question to ask it once that is done.
    pub(crate) fn ask_again(&mut self) -> Option<(u64, Selection)> {
        let selection = self.selection()?;
        self.request += 1;
        Some((self.request, selection))
    }

    /// The same value with something else selected, for a moment.
    pub(crate) fn about<R>(&mut self, choice: &Choice, ask: impl FnOnce(&Self) -> R) -> R {
        let facts = std::mem::replace(&mut self.facts, choice.known.clone());
        let selected = std::mem::replace(&mut self.choice, choice.clone());
        let answer = ask(self);
        self.choice = selected;
        self.facts = facts;
        answer
    }

    /// The user did this: what is known about the selection follows at once, so that the same key
    /// pressed again does the opposite.
    pub(crate) fn did(&mut self, action: &MailAction) {
        if *action == MailAction::Read(false) && self.reads_soon() {
            self.kept_unread.extend(self.reading.clone());
        }
        let facts = &mut self.facts;
        match action {
            MailAction::Read(read) => facts.unread = if *read { 0 } else { facts.messages },
            MailAction::Flag(FlagChange::Set | FlagChange::Until(_)) => {
                facts.flagged = facts.messages;
            }
            MailAction::Flag(_) => facts.flagged = 0,
            // They are thrown away once.
            MailAction::Delete => facts.drafts_here.clear(),
            MailAction::Categories { add, remove } => {
                let messages = facts.messages;
                facts
                    .categories
                    .retain(|(name, _)| !add.contains(name) && !remove.contains(name));
                facts
                    .categories
                    .extend(add.iter().map(|name| (name.clone(), messages)));
            }
            MailAction::MoveToLabel(label) => {
                let messages = facts.messages;
                facts
                    .categories
                    .retain(|(name, _)| name.key() != label.key());
                facts.categories.push((label.clone(), messages));
            }
            _ => {}
        }
    }

    /// Whether what is read still counts as unread, and will not for long.
    fn reads_soon(&self) -> bool {
        self.unseen
            && !self.choice.selecting
            && self.facts.unread > 0
            && self
                .reading
                .as_ref()
                .is_some_and(|read| !self.kept_unread.contains(read))
    }

    /// This is opened, perhaps again: it may count as read from now on.
    pub(crate) fn opens(&mut self, target: &ReadingTarget) {
        self.kept_unread.retain(|kept| kept != target);
    }

    /// A message was seen where `target` is read. False when the user kept it unread; else it is read, and
    /// what is known about the selection follows at once, before the core has written it.
    pub(crate) fn seen(&mut self, target: Option<&ReadingTarget>, message: MessageId) -> bool {
        let own = ReadingTarget::Message(message);
        if self
            .kept_unread
            .iter()
            .any(|kept| Some(kept) == target || *kept == own)
        {
            return false;
        }
        if target.is_some() && self.reading.as_ref() == target && !self.choice.selecting {
            self.facts.unread = self.facts.unread.saturating_sub(1);
        }
        true
    }

    pub(crate) fn categories(&self, account: AccountId) -> &[Category] {
        self.data.categories(account)
    }

    /// Whether a folder is Deleted Items or inside it.
    fn in_trash(&self, folder: FolderId) -> bool {
        let Some(tree) = self
            .data
            .folder(folder)
            .and_then(|(account, _)| self.data.tree(account))
        else {
            return false;
        };
        // The depth of the Deleted Items the row is under.
        let mut trash: Option<usize> = None;
        for row in &tree.rows {
            if trash.is_some_and(|depth| row.depth <= depth) {
                trash = None;
            }
            if row.role == FolderRole::DeletedItems {
                trash = Some(row.depth);
            }
            if row.id == folder {
                return trash.is_some();
            }
        }
        false
    }

    pub(crate) fn folder_facts(&self, id: FolderId) -> Option<FolderFacts> {
        let (_, folder) = self.data.folder(id)?;
        let favourite = |favourites: &my_mail_core::Favourites| {
            favourites.folders.iter().any(|folder| folder.id == id)
        };
        Some(FolderFacts {
            id,
            name: folder.name.clone(),
            role: folder.role,
            in_trash: self.in_trash(id),
            favourite: self.data.favourites().is_some_and(favourite),
            unread: folder.unread,
            total: folder.total,
        })
    }

    /// What is so now.
    pub(crate) fn situation(&self) -> Situation {
        let folder = match self.list.scope {
            Some(ListScope::Folder(id)) => self.folder_facts(id),
            _ => None,
        };
        let mut now = Situation {
            folder,
            list: self.list.scope,
            list_unread: self.list.unread,
            can_undo: self.history.is_some() || self.toast_undo,
            signed_out: self.all_accounts(|account| self.data.needs_sign_in(account.id)),
            no_replies: self.all_accounts(|account| !account.kind.has_automatic_replies()),
            no_shared_calendars: !self
                .data
                .accounts()
                .iter()
                .any(|account| account.kind.opens_shared_calendars()),
            no_reading_pane: self.agenda || self.contacts || self.one_pane,
            labels: self
                .account(true)
                .is_some_and(|account| self.data.has_labels(account)),
            ..Situation::default()
        };
        let away = !self.in_window && (self.agenda || self.contacts || self.place == Place::Outbox);
        now.tabs = self.list.tabs && !away && self.place == Place::List && !self.in_window;
        now.in_label = self.open_label().is_some() && !away;
        if away || self.choice.selection.is_none() {
            return now;
        }
        let place = self.facts.folder;
        now.selection.clone_from(&self.facts);
        if self.file().is_some() {
            // The core finds no such message in the accounts.
            now.selection = SelectionFacts {
                messages: 1,
                ..SelectionFacts::default()
            };
        }
        let folder = place.and_then(|id| self.data.folder(id));
        now.selected_in = folder.map(|(_, folder)| folder.role);
        if self.in_window {
            // No list: whether its message is where there are Focused and Other counts.
            now.tabs = folder.is_some_and(|(account, folder)| {
                folder.role == FolderRole::Inbox
                    && folder.loaded
                    && self.data.account_sorts(account)
            });
        }
        now.not_sorted = self
            .account(true)
            .is_some_and(|account| !self.data.account_sorts(account));
        now.selected_in_trash = place.is_some_and(|id| self.in_trash(id));
        now.invitation = self.invitation;
        now.takes_proposals = self.takes_proposals;
        // Without the reading pane a conversation is read when it is answered, and its newest message is
        // known then.
        let unread = self.in_place
            && !self.choice.selecting
            && matches!(self.reading, Some(ReadingTarget::Conversation(_)));
        now.one_to_answer = unread || self.to_answer().is_some();
        now.read_soon = self.reads_soon();
        now.pictures_allowed = !self.allowed_senders.is_empty();
        now
    }

    /// The label whose own list the selected messages are looked at in.
    pub(crate) fn open_label(&self) -> Option<&Category> {
        match self.list.scope {
            Some(ListScope::Label(id)) if self.place == Place::List && !self.in_window => {
                self.data.label(id).map(|(_, label)| label)
            }
            _ => None,
        }
    }

    /// Whether there are accounts, and `is` holds for each.
    pub(crate) fn all_accounts(&self, is: impl Fn(&AccountSummary) -> bool) -> bool {
        let accounts = self.data.accounts();
        !accounts.is_empty() && accounts.iter().all(is)
    }

    /// The message a reply is to: the one that is read, or the newest of the conversation.
    pub(crate) fn to_answer(&self) -> Option<MessageId> {
        match (self.reading.as_ref()?, &self.newest) {
            (ReadingTarget::Message(message), _) => Some(*message),
            (read, Some((target, newest))) if read == target => Some(*newest),
            // It is not shown yet; a conversation of one message is known all the same.
            _ => match self.choice.selection.as_ref()? {
                Selection::Messages(messages) if messages.len() == 1 => Some(messages[0]),
                _ => None,
            },
        }
    }

    /// The same, about this folder rather than the open one.
    pub(crate) fn situation_of(&self, folder: FolderId) -> Situation {
        Situation {
            folder: self.folder_facts(folder),
            ..self.situation()
        }
    }

    /// The message acted on, when it is a file: it is in no account, so only a little can be done with it.
    pub(crate) fn file(&self) -> Option<&OpenFile> {
        let ReadingTarget::Message(message) = self.reading.as_ref()? else {
            return None;
        };
        let mut files = self.files.iter();
        files.find(|file| self.in_window && file.message == *message)
    }

    /// Whether the interface has this command now. What has nowhere to go is not listed.
    pub(crate) fn offered(&self, id: CommandId) -> bool {
        if self.file().is_some() {
            return for_files(id);
        }
        match id {
            // Messages of several accounts have no one Inbox to go to.
            CommandId::MoveToInbox => self.facts.account.is_some(),
            // A Mac has its menu bar in its place (DESIGN §3.46).
            CommandId::MainMenu => !crate::system::is_mac(),
            _ => true,
        }
    }

    /// Whose own keys are heard: those of the calendar or of the contacts, while the main window shows them.
    pub(crate) fn key_place(&self) -> Option<KeyPlace> {
        if self.in_window {
            None
        } else if self.contacts {
            Some(KeyPlace::Contacts)
        } else {
            self.agenda.then_some(KeyPlace::Calendar)
        }
    }

    /// Where one can go.
    pub(crate) fn places(&self) -> Places {
        let accounts = self.data.accounts().iter();
        let names = accounts
            .clone()
            .map(|account| (account.id, self.data.name(account.id).to_owned()))
            .collect();
        let trees = accounts.filter_map(|account| self.data.tree(account.id));
        let mut places = Places::new(names, trees, self.settings.clone());
        for account in self.data.accounts() {
            if self.data.has_labels(account.id) {
                places = places.with_labels(account.id, self.data.categories(account.id));
            }
        }
        places
    }

    /// The account a new folder or category goes to: that of the selection, else that of the open
    /// folder, else the first.
    pub(crate) fn account(&self, of_selection: bool) -> Option<AccountId> {
        let selected = of_selection.then_some(self.facts.account).flatten();
        let open = || {
            self.list
                .scope
                .and_then(|scope| self.data.account_of(scope))
        };
        let first = || self.data.accounts().first().map(|account| account.id);
        selected.or_else(open).or_else(first)
    }

    /// The folder a row of the pane stands for.
    pub(crate) fn pane_folder(&self, row: i32) -> Option<FolderId> {
        match self.pane_row(row)?.key {
            Key::Favourite(id) | Key::Folder(id) => Some(id),
            _ => None,
        }
    }

    /// The user's favourites, in the order the pane shows them.
    pub(crate) fn shown_favourites(&self) -> Vec<FolderId> {
        let favourite = |row: &PaneRow| match row.key {
            Key::Favourite(folder) => Some(folder),
            _ => None,
        };
        self.pane.iter().filter_map(favourite).collect()
    }

    /// The favourite `step` places from this one.
    pub(crate) fn favourite_beside(&self, folder: FolderId, step: isize) -> Option<FolderId> {
        let shown = self.shown_favourites();
        let at = shown.iter().position(|one| *one == folder)?;
        shown.get(at.checked_add_signed(step)?).copied()
    }

    pub(crate) fn pane_row(&self, row: i32) -> Option<&PaneRow> {
        self.pane.get(usize::try_from(row).ok()?)
    }

    /// What dropping the selected messages on this row does, and the name of what it goes to.
    pub(crate) fn takes(&self, row: i32) -> Option<(MailAction, &str)> {
        if let Key::Label(id) = self.pane_row(row)?.key {
            let (account, label) = self.data.label(id)?;
            let takes = self.choice.selection.is_some()
                && takes_label(&self.facts, &label.name, account, self.leaves_for_a_label());
            return takes.then(|| {
                let action = MailAction::MoveToLabel(label.name.clone());
                (action, label.name.as_str())
            });
        }
        let folder = self.takes_into(row)?;
        let (_, row) = self.data.folder(folder)?;
        Some((MailAction::MoveTo(folder), row.name.as_str()))
    }

    /// Whether some of the selected messages may be where a label takes them out of: an Inbox, Spam, the bin or Snoozed.
    pub(crate) fn leaves_for_a_label(&self) -> bool {
        let Some(folder) = self.facts.folder else {
            return true;
        };
        let Some((account, row)) = self.data.folder(folder) else {
            return true;
        };
        let snoozed = self.data.tree(account).and_then(|tree| tree.snoozed);
        snoozed == Some(folder)
            || matches!(
                row.role,
                FolderRole::Inbox | FolderRole::JunkEmail | FolderRole::DeletedItems
            )
    }

    /// The folder of a row the selected messages can be dropped on: one of their own account that
    /// they are not all in already. Nothing is put in Snoozed by hand.
    fn takes_into(&self, row: i32) -> Option<FolderId> {
        let folder = self.pane_folder(row)?;
        let (account, _) = self.data.folder(folder)?;
        let snoozed = self.data.tree(account).and_then(|tree| tree.snoozed);
        let takes =
            self.choice.selection.is_some() && takes_drop(&self.facts, folder, account, snoozed);
        takes.then_some(folder)
    }

    /// What the quick actions of a row of the list go by.
    pub(crate) fn row_marks(&self, row: i32) -> RowMarks {
        let at = usize::try_from(row)
            .ok()
            .and_then(|row| row.checked_sub(self.rows.0));
        at.and_then(|at| self.rows.1.get(at))
            .copied()
            .unwrap_or_default()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use my_mail_core::{
        AccountCategories, AccountKind, AccountSummary, Activity, CategoryColour, CategoryName,
        ConversationKey, FavouriteFolder, FolderName, FolderRow, LabelId, ListId, MessageId,
        UndoHistory,
    };

    use my_mail_core::writing::DraftId;

    use my_mail_core::commands::availability;

    use super::super::mail_data::tests::{
        account, activity, favourites, folder, folder_id, label, labels_of, sync, tree,
    };
    use super::*;

    pub(crate) fn message(id: i64) -> MessageId {
        MessageId::from_raw(id).expect("a message's id")
    }

    fn inside(row: FolderRow, depth: usize) -> FolderRow {
        FolderRow { depth, ..row }
    }

    /// Work with folders 1 to 9 and Personal with 21 to 23; the Inbox of Work is open.
    pub(crate) fn acting() -> (Acting, AccountSummary, AccountSummary) {
        let work = account(AccountKind::WorkOrSchool, "alex.morgan@example.com");
        let home = account(AccountKind::Personal, "alex.morgan@example.org");
        let mut acting = Acting::default();
        acting.apply(&Event::Accounts(vec![work.clone(), home.clone()]));
        let mut folders = tree(
            &work,
            vec![
                folder(1, "Inbox", FolderRole::Inbox, 7),
                folder(2, "Archive", FolderRole::Archive, 0),
                folder(3, "Deleted Items", FolderRole::DeletedItems, 0),
                inside(folder(4, "Old", FolderRole::Regular, 0), 1),
                folder(5, "Junk Email", FolderRole::JunkEmail, 1),
                folder(6, "Snoozed", FolderRole::Regular, 0),
                folder(7, "Clients", FolderRole::Regular, 0),
                folder(8, "Projects", FolderRole::Regular, 0),
                inside(folder(9, "Q4 reports", FolderRole::Regular, 0), 1),
            ],
        );
        if let Event::Mail(MailEvent::Folders(folders)) = &mut folders {
            folders.snoozed = Some(folder_id(6));
            folders.recent = vec![folder_id(8), folder_id(9)];
        }
        acting.apply(&folders);
        acting.apply(&tree(
            &home,
            vec![
                folder(21, "Inbox", FolderRole::Inbox, 3),
                folder(22, "Deleted Items", FolderRole::DeletedItems, 0),
                folder(23, "Travel", FolderRole::Regular, 0),
            ],
        ));
        acting.apply(&favourites(vec![FavouriteFolder {
            id: folder_id(8),
            account: work.id,
            name: FolderName::new("Projects"),
            role: FolderRole::Regular,
            unread: 0,
            total: 2,
        }]));
        acting.list = OpenList {
            scope: Some(ListScope::Folder(folder_id(1))),
            unread: 7,
            tabs: true,
        };
        let row = |key, account: &AccountSummary| PaneRow {
            key,
            account: Some(account.id),
            expanded: false,
            needs_sign_in: false,
        };
        acting.pane = vec![
            PaneRow {
                account: None,
                ..row(Key::AllInboxes, &work)
            },
            row(Key::Favourite(folder_id(8)), &work),
            row(Key::Account(work.id), &work),
            row(Key::Folder(folder_id(1)), &work),
            row(Key::Folder(folder_id(3)), &work),
            row(Key::Folder(folder_id(6)), &work),
            row(Key::Folder(folder_id(7)), &work),
            row(Key::Account(home.id), &home),
            row(Key::Folder(folder_id(23)), &home),
        ];
        (acting, work, home)
    }

    /// `messages` selected in the folder `folder` of `account`.
    pub(crate) fn choose(acting: &mut Acting, account: AccountId, folder: i64, messages: u32) {
        let rows = (1..=i64::from(messages)).map(message).collect();
        acting.choose(Choice {
            selection: Some(Selection::Rows {
                list: ListId(1),
                rows,
                messages: Vec::new(),
                up_to: None,
            }),
            selecting: messages > 1,
            everything: false,
            known: SelectionFacts {
                messages,
                account: Some(account),
                folder: Some(folder_id(folder)),
                ..SelectionFacts::default()
            },
            total: Some(214),
        });
    }

    fn answer(request: u64, facts: SelectionFacts) -> Event {
        Event::Mail(MailEvent::Did(ActionEvent::Selection { request, facts }))
    }

    #[test]
    fn what_the_rows_say_counts_until_the_core_answers() {
        let (mut acting, work, _) = acting();
        choose(&mut acting, work.id, 1, 2);
        assert_eq!(acting.situation().selection.messages, 2);
        assert_eq!(acting.situation().selected_in, Some(FolderRole::Inbox));
        let request = acting.request;
        let facts = SelectionFacts {
            messages: 5,
            up_to: Some(message(90)),
            ..acting.facts().clone()
        };
        // An answer that is older than the selection is not about it.
        assert!(!acting.apply(&answer(request - 1, SelectionFacts::default())));
        assert_eq!(acting.facts().messages, 2);
        assert!(acting.apply(&answer(request, facts)));
        assert_eq!(acting.facts().messages, 5);
        // What came in after it is not touched.
        let Some(Selection::Rows { up_to, .. }) = acting.selection() else {
            panic!("rows are selected");
        };
        assert_eq!(up_to, Some(message(90)));
        // The list says the same selection again: what was heard stays.
        let same = acting.choice().clone();
        assert_eq!(acting.choose(same), request);
        assert_eq!(acting.facts().messages, 5);
    }

    #[test]
    fn without_the_reading_pane_a_conversation_is_answered_unread() {
        let (mut acting, work, _) = acting();
        choose(&mut acting, work.id, 1, 1);
        acting.facts.messages = 3;
        let key = ConversationKey {
            place: folder_id(1).into(),
            conversation: "c1".parse().unwrap(),
        };
        acting.reading = Some(ReadingTarget::Conversation(key));
        assert!(!acting.situation().one_to_answer, "it is still being read");
        acting.in_place = true;
        assert!(acting.situation().one_to_answer);
        assert_eq!(
            acting.to_answer(),
            None,
            "which one is known when it is read"
        );
        acting.choice.selecting = true;
        assert!(!acting.situation().one_to_answer, "several are selected");
    }

    #[test]
    fn what_no_account_has_is_known() {
        let (mut acting, work, home) = acting();
        assert!(!acting.situation().signed_out && !acting.situation().no_replies);
        acting.apply(&sync(&work, activity(Activity::NeedsSignIn)));
        assert!(
            !acting.situation().signed_out,
            "the other one can be reached"
        );
        acting.apply(&sync(&home, activity(Activity::NeedsSignIn)));
        assert!(acting.situation().signed_out);
        assert!(!Acting::default().situation().signed_out, "there is none");
        assert!(!acting.situation().no_reading_pane);
        acting.agenda = true;
        assert!(acting.situation().no_reading_pane);
        acting.agenda = false;
        acting.one_pane = true;
        assert!(acting.situation().no_reading_pane);
    }

    #[test]
    fn a_colleague_s_calendar_needs_a_work_account_of_microsofts() {
        let (mut acting, work, home) = acting();
        assert!(!acting.situation().no_shared_calendars);
        acting.apply(&Event::Accounts(vec![home]));
        assert!(acting.situation().no_shared_calendars);
        acting.apply(&Event::Accounts(vec![work]));
        assert!(!acting.situation().no_shared_calendars);
        assert!(Acting::default().situation().no_shared_calendars);
    }

    #[test]
    fn a_result_that_is_read_is_acted_on() {
        let (mut acting, work, _) = acting();
        choose(&mut acting, work.id, 1, 2);
        assert!(acting.choose_instead(Read::Message(message(40))).is_some());
        assert_eq!(
            acting.selection(),
            Some(Selection::Messages(vec![message(40)]))
        );
        // The list goes on behind it.
        choose(&mut acting, work.id, 1, 3);
        assert_eq!(acting.facts().messages, 1);
        // What its row says counts until the core has answered; a draft that only this computer has is
        // no message.
        let draft = DraftId::from_raw(4).unwrap();
        let known = SelectionFacts {
            drafts_here: vec![draft],
            ..SelectionFacts::default()
        };
        acting.choose_instead(Read::Result(message(41), known.clone()));
        assert_eq!(acting.situation().selection, known);
        acting.did(&MailAction::Delete);
        assert_eq!(acting.situation().selection, SelectionFacts::default());
        acting.choose_instead(Read::Nothing);
        assert_eq!(acting.selection(), None);
        acting.choose_instead(Read::Selected);
        assert_eq!(acting.facts().messages, 3);
        assert_eq!(
            acting.choose_instead(Read::Selected),
            None,
            "nothing is over it"
        );
        assert_eq!(acting.facts().messages, 3);
    }

    #[test]
    fn nothing_is_selected_under_the_agenda() {
        let (mut acting, work, _) = acting();
        choose(&mut acting, work.id, 1, 2);
        acting.agenda = true;
        let now = acting.situation();
        assert_eq!(now.selection, SelectionFacts::default());
        assert!(!now.tabs);
        assert!(now.folder.is_some(), "the folder is still open");
        acting.agenda = false;
        acting.contacts = true;
        assert_eq!(acting.situation().selection, SelectionFacts::default());
        assert!(acting.situation().no_reading_pane);
        acting.contacts = false;
        // Under the results of a search there are none either, but what is read is acted on.
        acting.place = Place::Results;
        assert!(!acting.situation().tabs);
        acting.place = Place::List;
        acting.choose(Choice::default());
        assert_eq!(acting.situation().selection.messages, 0);
        assert!(acting.situation().tabs);
    }

    #[test]
    fn a_message_goes_to_other_only_where_its_account_sorts_its_mail() {
        let (mut acting, work, _) = acting();
        choose(&mut acting, work.id, 1, 1);
        assert!(!acting.situation().not_sorted);
        acting.in_window = true;
        assert!(acting.situation().tabs);
        let Event::Mail(MailEvent::Folders(mut unsorted)) =
            tree(&work, vec![folder(1, "Inbox", FolderRole::Inbox, 0)])
        else {
            unreachable!("a tree");
        };
        unsorted.sorts_focused = false;
        acting
            .data
            .apply(&Event::Mail(MailEvent::Folders(unsorted)));
        let now = acting.situation();
        assert!(now.not_sorted && !now.tabs);
    }

    #[test]
    fn in_its_own_window_a_message_goes_to_other_when_it_is_in_an_inbox() {
        let (mut acting, work, _) = acting();
        choose(&mut acting, work.id, 1, 1);
        // Whatever the main window shows.
        acting.agenda = true;
        acting.in_window = true;
        assert!(acting.situation().tabs);
        choose(&mut acting, work.id, 7, 2);
        assert!(!acting.situation().tabs);
    }

    #[test]
    fn a_folder_in_deleted_items_is_in_the_trash() {
        let (mut acting, work, _) = acting();
        let trash = |id| {
            acting
                .folder_facts(folder_id(id))
                .map(|facts| facts.in_trash)
        };
        assert_eq!(trash(3), Some(true));
        assert_eq!(trash(4), Some(true));
        assert_eq!(trash(5), Some(false), "the one after it is not");
        assert_eq!(trash(99), None);
        assert!(acting.folder_facts(folder_id(8)).unwrap().favourite);
        choose(&mut acting, work.id, 4, 1);
        assert!(acting.situation().selected_in_trash);
        let own = acting.situation_of(folder_id(7));
        assert_eq!(own.folder.unwrap().name.as_str(), "Clients");
    }

    #[test]
    fn messages_go_only_to_other_folders_of_their_account() {
        let (mut acting, work, _) = acting();
        assert_eq!(acting.takes(1), None, "nothing is selected");
        choose(&mut acting, work.id, 1, 2);
        let takes: Vec<bool> = (-1..9).map(|row| acting.takes(row).is_some()).collect();
        assert_eq!(
            takes,
            [
                false, // the empty space
                false, // All inboxes
                true,  // Projects, among the favourites
                false, // Work
                false, // Inbox: they are there
                true,  // Deleted Items
                false, // Snoozed
                true,  // Clients
                false, // Personal
                false, // Travel: another account's
            ]
        );
    }

    #[test]
    fn an_answer_from_before_the_last_action_is_not_heard() {
        let (mut acting, work, _) = acting();
        assert_eq!(acting.ask_again(), None, "nothing is selected");
        choose(&mut acting, work.id, 1, 1);
        let before = acting.request;
        let said = |unread| SelectionFacts {
            unread,
            ..acting.facts().clone()
        };
        let (read, unread) = (said(0), said(1));
        acting.did(&MailAction::Read(false));
        let (request, selection) = acting.ask_again().unwrap();
        assert_eq!(Some(selection), acting.selection());
        assert!(!acting.apply(&answer(before, read)));
        assert_eq!(acting.facts().unread, 1);
        assert!(availability(CommandId::MarkRead, &acting.situation()).is_ok());
        assert!(acting.apply(&answer(request, unread)));
    }

    #[test]
    fn a_message_that_was_seen_is_read_at_once() {
        let (mut acting, work, _) = acting();
        choose(&mut acting, work.id, 1, 1);
        acting.facts.unread = 1;
        let read = ReadingTarget::Message(message(1));
        acting.reading = Some(read.clone());
        // Something else that is left just now says nothing of it.
        assert!(acting.seen(Some(&ReadingTarget::Message(message(2))), message(2)));
        assert!(acting.seen(None, message(2)));
        assert_eq!(acting.facts().unread, 1);
        assert!(acting.seen(Some(&read), message(1)));
        assert_eq!(acting.facts().unread, 0);
        assert!(availability(CommandId::MarkUnread, &acting.situation()).is_ok());
        assert!(acting.seen(Some(&read), message(1)));
        assert_eq!(acting.facts().unread, 0);
        // Several are selected: how many of them are unread is another matter.
        acting.facts.unread = 1;
        acting.choice.selecting = true;
        assert!(acting.seen(Some(&read), message(1)));
        assert_eq!(acting.facts().unread, 1);
    }

    #[test]
    fn a_message_is_kept_unread_before_it_counts_as_read() {
        let (mut acting, work, _) = acting();
        choose(&mut acting, work.id, 1, 1);
        acting.facts.unread = 1;
        let read = ReadingTarget::Message(message(1));
        acting.reading = Some(read.clone());
        let ready =
            |acting: &Acting| availability(CommandId::MarkUnread, &acting.situation()).is_ok();
        assert!(!ready(&acting), "nothing will mark it");
        acting.unseen = true;
        assert!(ready(&acting));
        acting.did(&MailAction::Read(false));
        assert!(!ready(&acting), "it is kept");
        assert!(!acting.seen(Some(&read), message(1)));
        assert!(!acting.seen(None, message(1)), "nor when it was left");
        assert_eq!(acting.facts().unread, 1);
        // Opened again it counts as read, as any other.
        acting.opens(&read);
        assert!(ready(&acting));
        assert!(acting.seen(Some(&read), message(1)));
        assert_eq!(acting.facts().unread, 0);
    }

    #[test]
    fn the_next_key_goes_by_what_was_just_done() {
        let (mut acting, work, _) = acting();
        choose(&mut acting, work.id, 1, 3);
        acting.did(&MailAction::Flag(FlagChange::Set));
        assert_eq!(acting.facts().flagged, 3);
        acting.did(&MailAction::Flag(FlagChange::Clear));
        assert_eq!(acting.facts().flagged, 0);
        acting.did(&MailAction::Read(false));
        assert_eq!(acting.facts().unread, 3);
        acting.did(&MailAction::Read(true));
        assert_eq!(acting.facts().unread, 0);
        let travel = CategoryName::new("Travel").expect("a name");
        acting.did(&MailAction::Categories {
            add: vec![travel.clone()],
            remove: Vec::new(),
        });
        assert_eq!(acting.facts().categories, [(travel.clone(), 3)]);
        acting.did(&MailAction::Categories {
            add: Vec::new(),
            remove: vec![travel],
        });
        assert_eq!(acting.facts().categories, [] as [(CategoryName, u32); 0]);
        acting.did(&MailAction::Archive);
        assert_eq!(acting.facts().messages, 3);
    }

    #[test]
    fn categories_and_the_history_are_kept_as_told() {
        let (mut acting, work, home) = acting();
        assert_eq!(acting.categories(work.id), [] as [Category; 0]);
        let list = AccountCategories {
            account: work.id,
            tags: my_mail_core::Tags::Categories,
            categories: vec![Category {
                id: LabelId::from_raw(1).expect("an id"),
                name: CategoryName::new("Travel").expect("a name"),
                colour: CategoryColour::NONE,
                messages: 2,
                unread: 1,
                shown: true,
            }],
        };
        assert!(acting.apply(&Event::Mail(MailEvent::Did(ActionEvent::Categories(list)))));
        assert_eq!(acting.categories(work.id).len(), 1);
        assert!(!acting.situation().can_undo);
        acting.toast_undo = true;
        assert!(acting.situation().can_undo);
        let nothing = ActionEvent::History(UndoHistory::default());
        assert!(acting.apply(&Event::Mail(MailEvent::Did(nothing))));
        // An account that left takes its categories along.
        acting.apply(&Event::Accounts(vec![home]));
        assert_eq!(acting.categories(work.id), [] as [Category; 0]);
    }

    #[test]
    fn new_things_go_to_the_account_that_is_looked_at() {
        let (mut acting, work, home) = acting();
        assert_eq!(acting.account(true), Some(work.id));
        choose(&mut acting, home.id, 21, 1);
        assert_eq!(acting.account(true), Some(home.id));
        assert_eq!(acting.account(false), Some(work.id));
        acting.list.scope = Some(ListScope::AllInboxes);
        assert_eq!(acting.account(false), Some(work.id));
        assert_eq!(Acting::default().account(true), None);
    }

    #[test]
    fn what_cannot_be_done_is_not_offered() {
        let (mut acting, work, _) = acting();
        assert!(acting.offered(CommandId::ViewSource));
        assert!(acting.offered(CommandId::Reply));
        assert!(!acting.offered(CommandId::MoveToInbox));
        choose(&mut acting, work.id, 2, 1);
        assert!(acting.offered(CommandId::MoveToInbox));
        assert!(acting.offered(CommandId::Archive));
    }

    #[test]
    fn rows_say_whether_they_are_flagged() {
        let acting = Acting {
            rows: (
                10,
                vec![
                    RowMarks {
                        flagged: false,
                        here: true,
                    },
                    RowMarks {
                        flagged: true,
                        here: false,
                    },
                ],
            ),
            ..Acting::default()
        };
        assert!(acting.row_marks(11).flagged && !acting.row_marks(11).here);
        assert!(acting.row_marks(10).here && !acting.row_marks(10).flagged);
        for row in [-1, 0, 12] {
            assert_eq!(acting.row_marks(row), RowMarks::default(), "{row}");
        }
    }

    /// Personal as Gmail, with the labels Travel (31) and Receipts (32); its Travel is open.
    pub(crate) fn with_labels() -> (Acting, AccountSummary) {
        let (mut acting, _, home) = acting();
        let mut travel = label(31, "Travel", true);
        travel.unread = 4;
        acting.apply(&labels_of(
            home.id,
            vec![travel, label(32, "Receipts", false)],
        ));
        acting.list.scope = Some(ListScope::Label(label_id(31)));
        let row = PaneRow {
            key: Key::Label(label_id(31)),
            account: Some(home.id),
            expanded: false,
            needs_sign_in: false,
        };
        acting.pane.push(row);
        (acting, home)
    }

    pub(crate) fn label_id(id: i64) -> LabelId {
        LabelId::from_raw(id).expect("a label's id")
    }

    #[test]
    fn in_a_label_s_list_the_words_and_places_are_of_labels() {
        let (mut acting, home) = with_labels();
        choose(&mut acting, home.id, 21, 2);
        assert_eq!(acting.account(false), Some(home.id));
        assert_eq!(
            acting.open_label().map(|one| one.name.as_str()),
            Some("Travel")
        );
        let now = acting.situation();
        assert!(now.in_label && now.labels);
        assert_eq!(acting.places().pick_labels(None, None, "", 9).len(), 2);
        // Under the agenda the list is not looked at.
        acting.agenda = true;
        assert!(!acting.situation().in_label);
        acting.agenda = false;
        // An account with categories offers none of them as a place.
        let (work, _, _) = super::tests::acting();
        assert!(!work.situation().labels);
        assert_eq!(work.places().pick_labels(None, None, "", 9), []);
    }

    #[test]
    fn a_label_takes_messages_that_it_would_change() {
        let (mut acting, home) = with_labels();
        let row = i32::try_from(acting.pane.len()).unwrap() - 1;
        let takes = |acting: &Acting| {
            acting
                .takes(row)
                .map(|(action, name)| (action, name.to_owned()))
        };
        assert_eq!(takes(&acting), None, "nothing is selected");
        let travel = CategoryName::new("Travel").expect("a name");
        let moved = (MailAction::MoveToLabel(travel.clone()), "Travel".to_owned());
        // In the Inbox, with the label or without it.
        choose(&mut acting, home.id, 21, 2);
        assert_eq!(takes(&acting), Some(moved.clone()));
        acting.did(&moved.0);
        assert_eq!(acting.facts().categories, [(travel, 2)]);
        // It takes them out of the bin, Spam and Snoozed too, whether they have it or not.
        let mut told = acting.data.tree(home.id).expect("its folders").clone();
        told.rows.push(folder(24, "Spam", FolderRole::JunkEmail, 0));
        told.rows
            .push(folder(25, "Snoozed", FolderRole::Regular, 0));
        told.snoozed = Some(folder_id(25));
        acting.apply(&Event::Mail(MailEvent::Folders(told)));
        for place in [22, 24, 25] {
            choose(&mut acting, home.id, place, 2);
            acting.did(&moved.0);
            assert_eq!(takes(&acting), Some(moved.clone()), "{place}");
        }
        // Elsewhere: only where one of them has not got it.
        choose(&mut acting, home.id, 23, 3);
        assert_eq!(takes(&acting), Some(moved));
        acting.facts.categories = vec![(CategoryName::new("travel").expect("a name"), 3)];
        assert_eq!(takes(&acting), None);
        let work = acting.data.accounts()[0].id;
        choose(&mut acting, work, 1, 4);
        assert_eq!(takes(&acting), None, "another account's");
    }
}
