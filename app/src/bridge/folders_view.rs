//! What the `Folders` model shows: the favourites, then each account with its folders, without what
//! is collapsed; which of them is open; and what its invokables ask of the core. Plain Rust,
//! tested without Qt; the `QObject` replays the changes on the model (ARCHITECTURE §9.3).

use std::collections::HashMap;

use my_mail_core::{
    AccountId, CountShown, Event, FolderId, FolderRole, LabelId, ListScope, MailCommand, MailEvent,
    PaneRow, category_colour_id, nest,
};

use super::list_rows::common;
use super::mail_data::{MailData, provider};
use super::writing_text as words;

/// What a row stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    AllInboxes,
    Flagged,
    Drafts,
    /// What waits to go out, while there is something.
    Outbox,
    /// A folder among the favourites.
    Favourite(FolderId),
    Account(AccountId),
    Folder(FolderId),
    /// The heading over an account's labels.
    Labels(AccountId),
    Label(LabelId),
    /// The placeholders of an account whose folders are not here yet.
    Loading(AccountId),
    /// A new folder of the account whose name is being typed.
    New(AccountId),
}

impl Key {
    /// The list the row opens.
    fn scope(self) -> Option<ListScope> {
        match self {
            Self::AllInboxes => Some(ListScope::AllInboxes),
            Self::Flagged => Some(ListScope::Flagged),
            Self::Drafts => Some(ListScope::Drafts),
            Self::Favourite(folder) | Self::Folder(folder) => Some(ListScope::Folder(folder)),
            Self::Label(label) => Some(ListScope::Label(label)),
            Self::Outbox | Self::Account(_) | Self::Labels(_) | Self::Loading(_) | Self::New(_) => {
                None
            }
        }
    }

    fn kind(self) -> &'static str {
        match self {
            Self::AllInboxes | Self::Flagged | Self::Drafts | Self::Outbox | Self::Favourite(_) => {
                "favourite"
            }
            Self::Account(_) => "account",
            Self::Folder(_) | Self::New(_) => "folder",
            Self::Labels(_) => "heading",
            Self::Label(_) => "label",
            Self::Loading(_) => "loading",
        }
    }
}

/// One row, as the model shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // one flag per role
pub(crate) struct Row {
    pub(crate) key: Key,
    pub(crate) kind: &'static str,
    pub(crate) name: String,
    pub(crate) provider: &'static str,
    /// The colour of a label's dot; empty without one.
    pub(crate) colour: &'static str,
    pub(crate) depth: i32,
    pub(crate) count: String,
    pub(crate) count_unread: bool,
    pub(crate) expandable: bool,
    pub(crate) expanded: bool,
    pub(crate) needs_sign_in: bool,
    pub(crate) current: bool,
    pub(crate) spoken_name: String,
    /// The account the row is of, for signing in again.
    pub(crate) account: Option<AccountId>,
}

/// A step that turns the rows shown into new ones; positions are those of the moment it is made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
    Remove { first: usize, count: usize },
    Insert { first: usize, rows: Vec<Row> },
    Change { at: usize, row: Row },
}

/// What the object does after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    /// Tell the core.
    Send(MailCommand),
    /// Show this list.
    Open(ListScope),
    /// Show the outbox in its place.
    OpenOutbox,
    /// Another folder was opened from elsewhere: the keys go to it.
    Reveal,
}

/// The folder pane.
#[derive(Debug, Default)]
pub(crate) struct FoldersView {
    data: MailData,
    /// The row whose list is open.
    open: Option<Key>,
    /// What the user collapsed or expanded a moment ago, until the core says the same. The flag:
    /// an event that did not know of it yet has come.
    turned: HashMap<PaneRow, (bool, bool)>,
    /// An account that was just added: its Inbox opens as soon as its folders are here.
    awaited: Option<AccountId>,
    /// A new folder is being named: its account, and the folder it goes in.
    naming: Option<(AccountId, Option<FolderId>)>,
    /// How many messages wait to go out, and how many of them need the user.
    outbox: (usize, usize),
    /// The outbox stands in the place of the list.
    outbox_shown: bool,
}

impl FoldersView {
    pub(crate) fn apply(&mut self, event: &Event) -> Vec<Effect> {
        if !self.data.apply(event) {
            return Vec::new();
        }
        self.settle(event);
        if self.data.accounts().is_empty() {
            self.open = None;
        }
        if self.gone() {
            self.open = None;
        }
        self.start()
    }

    /// Forgets what the user turned once the core says the same, or has said otherwise twice: the
    /// first time may have been written before it heard of the click.
    fn settle(&mut self, event: &Event) {
        let data = &self.data;
        self.turned.retain(|row, (collapsed, late)| {
            let kept = match row {
                PaneRow::Account(id) => data.tree(*id).map(|tree| (*id, tree.collapsed)),
                PaneRow::Folder(id) => data
                    .folder(*id)
                    .map(|(account, folder)| (account, folder.collapsed)),
            };
            let Some((account, kept)) = kept else {
                return false;
            };
            match event {
                Event::Mail(MailEvent::Folders(tree)) if tree.account == account => {
                    kept != *collapsed && !std::mem::replace(late, true)
                }
                _ => true,
            }
        });
    }

    /// Whether the folder that is open is not there any more.
    fn gone(&self) -> bool {
        match self.open.and_then(Key::scope) {
            Some(ListScope::Folder(id)) => self.data.folder(id).is_none(),
            Some(ListScope::Label(id)) => self.data.label(id).is_none(),
            _ => false,
        }
    }

    /// With nothing open, opens the first account's Inbox, or that of the next one while the first
    /// has none yet. It waits for an account whose stored folders are still on their way.
    fn start(&mut self) -> Vec<Effect> {
        if let Some(account) = self.awaited
            && self.data.account(account).is_some()
        {
            let effects = self.open_inbox_of(account);
            if !effects.is_empty() {
                return effects;
            }
        }
        if self.open.is_some() {
            return Vec::new();
        }
        for account in self.data.accounts() {
            if self.data.tree(account.id).is_none() {
                return Vec::new();
            }
            if let Some(inbox) = self.data.inbox(account.id) {
                let id = inbox.id;
                self.open = Some(Key::Folder(id));
                return vec![Effect::Open(ListScope::Folder(id)), Effect::Reveal];
            }
        }
        Vec::new()
    }

    /// The list that was open is closed: its folder is gone.
    pub(crate) fn closed(&mut self, scope: ListScope) -> Vec<Effect> {
        if self.open.and_then(Key::scope) != Some(scope) {
            return Vec::new();
        }
        self.open = None;
        self.start()
    }

    /// "Go to Inbox": the Inbox of the account whose folder or label is open, else of the first that has
    /// one.
    pub(crate) fn go_to_inbox(&mut self) -> Vec<Effect> {
        let here = self
            .open
            .and_then(Key::scope)
            .and_then(|scope| self.data.account_of(scope));
        let others = self.data.accounts().iter().map(|account| account.id);
        let Some(inbox) = here
            .into_iter()
            .chain(others)
            .find_map(|account| self.data.inbox(account))
        else {
            return Vec::new();
        };
        let id = inbox.id;
        self.awaited = None;
        self.open = Some(Key::Folder(id));
        vec![Effect::Open(ListScope::Folder(id)), Effect::Reveal]
    }

    /// The user added this account, or went to it from the sign-in card: its Inbox opens, now or
    /// when its folders have come, unless the user opens something else before that.
    pub(crate) fn show_account(&mut self, account: AccountId) -> Vec<Effect> {
        self.awaited = Some(account);
        self.open_inbox_of(account)
    }

    /// Shows the Inbox mail came to: of this account, or of all. One that is open and has it stays.
    pub(crate) fn show_inbox(&mut self, account: Option<AccountId>) -> Vec<Effect> {
        let here = self.open.and_then(Key::scope);
        let inbox = account.map(|account| self.data.inbox(account).map(|inbox| inbox.id));
        let shows = match (here, inbox) {
            (Some(ListScope::AllInboxes), _) => true,
            (Some(ListScope::Folder(open)), Some(inbox)) => Some(open) == inbox,
            _ => false,
        };
        match (here.filter(|_| shows), account) {
            // Without a filter that hides it.
            (Some(scope), _) => vec![Effect::Open(scope)],
            (None, Some(account)) => self.open_inbox_of(account),
            (None, None) => {
                self.awaited = None;
                self.open = Some(Key::AllInboxes);
                vec![Effect::Open(ListScope::AllInboxes), Effect::Reveal]
            }
        }
    }

    fn open_inbox_of(&mut self, account: AccountId) -> Vec<Effect> {
        let Some(id) = self.data.inbox(account).map(|inbox| inbox.id) else {
            return Vec::new();
        };
        self.awaited = None;
        self.open = Some(Key::Folder(id));
        let mut effects = self.set_expanded(Key::Account(account), true);
        effects.extend([Effect::Open(ListScope::Folder(id)), Effect::Reveal]);
        effects
    }

    /// A new folder's name is typed in a row of its own, which is on screen.
    pub(crate) fn name_new(&mut self, account: AccountId, parent: Option<FolderId>) -> Vec<Effect> {
        self.naming = Some((account, parent));
        let mut effects = self.set_expanded(Key::Account(account), true);
        if let Some(parent) = parent {
            effects.extend(self.uncover(parent));
            effects.extend(self.set_expanded(Key::Folder(parent), true));
        }
        effects
    }

    /// The name was typed, or is not wanted.
    pub(crate) fn end_naming(&mut self) {
        self.naming = None;
    }

    /// Expands everything a folder is under.
    pub(crate) fn uncover(&mut self, folder: FolderId) -> Vec<Effect> {
        let Some((account, row)) = self.data.folder(folder) else {
            return Vec::new();
        };
        let mut depth = row.depth;
        let mut above = Vec::new();
        if let Some(tree) = self.data.tree(account) {
            let before = tree.rows.iter().take_while(|row| row.id != folder);
            for row in before.collect::<Vec<_>>().into_iter().rev() {
                if row.depth < depth {
                    depth = row.depth;
                    above.push(row.id);
                }
            }
        }
        let mut effects = self.set_expanded(Key::Account(account), true);
        for parent in above {
            effects.extend(self.set_expanded(Key::Folder(parent), true));
        }
        effects
    }

    /// Opens a folder in its account's tree, and brings it on screen.
    pub(crate) fn show_folder(&mut self, folder: FolderId) -> Vec<Effect> {
        if self.data.folder(folder).is_none() {
            return Vec::new();
        }
        let mut effects = self.uncover(folder);
        effects.extend(self.open_row(Key::Folder(folder)));
        effects.push(Effect::Reveal);
        effects
    }

    /// Opens a label. One that is not shown in the pane has no row to bring on screen.
    pub(crate) fn show_label(&mut self, label: LabelId) -> Vec<Effect> {
        let Some((account, one)) = self.data.label(label) else {
            return Vec::new();
        };
        let shown = one.shown;
        let mut effects = Vec::new();
        if shown {
            effects.extend(self.set_expanded(Key::Account(account), true));
        }
        effects.extend(self.open_row(Key::Label(label)));
        if shown {
            effects.push(Effect::Reveal);
        }
        effects
    }

    pub(crate) fn set_outbox(&mut self, all: usize, needing: usize) {
        self.outbox = (all, needing);
    }

    pub(crate) fn set_outbox_shown(&mut self, shown: bool) {
        self.outbox_shown = shown;
    }

    pub(crate) fn open_row(&mut self, key: Key) -> Vec<Effect> {
        if key == Key::Outbox {
            return vec![Effect::OpenOutbox];
        }
        let Some(scope) = key.scope() else {
            return Vec::new();
        };
        self.awaited = None;
        self.open = Some(key);
        vec![Effect::Open(scope)]
    }

    pub(crate) fn set_expanded(&mut self, key: Key, expanded: bool) -> Vec<Effect> {
        let row = match key {
            Key::Account(id) => PaneRow::Account(id),
            Key::Folder(id)
                if self
                    .data
                    .folder(id)
                    .is_some_and(|(_, folder)| folder.has_children) =>
            {
                PaneRow::Folder(id)
            }
            _ => return Vec::new(),
        };
        if self.collapsed(row) != expanded {
            return Vec::new();
        }
        let collapsed = !expanded;
        self.turned.insert(row, (collapsed, false));
        vec![Effect::Send(MailCommand::SetCollapsed { row, collapsed })]
    }

    /// Whether a row is collapsed: as the user just turned it, or as the core keeps it.
    fn collapsed(&self, row: PaneRow) -> bool {
        if let Some((collapsed, _)) = self.turned.get(&row) {
            return *collapsed;
        }
        match row {
            PaneRow::Account(id) => self.data.tree(id).is_some_and(|tree| tree.collapsed),
            PaneRow::Folder(id) => self
                .data
                .folder(id)
                .is_some_and(|(_, folder)| folder.collapsed),
        }
    }

    /// What the menu offers for a row: `add` or `remove`; nothing for the three favourites every
    /// user has.
    pub(crate) fn favourite_action(&self, key: Key) -> &'static str {
        match key {
            Key::Favourite(_) => "remove",
            Key::Folder(id) if self.is_favourite(id) => "remove",
            Key::Folder(_) => "add",
            _ => "",
        }
    }

    fn is_favourite(&self, id: FolderId) -> bool {
        self.data
            .favourites()
            .is_some_and(|favourites| favourites.folders.iter().any(|folder| folder.id == id))
    }

    pub(crate) fn set_favourite(&self, key: Key, favourite: bool) -> Vec<Effect> {
        let (Key::Favourite(folder) | Key::Folder(folder)) = key else {
            return Vec::new();
        };
        if self.is_favourite(folder) == favourite {
            return Vec::new();
        }
        vec![Effect::Send(MailCommand::SetFavourite {
            folder,
            favourite,
        })]
    }

    /// The pane's rows as they are now.
    pub(crate) fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        self.add_favourites(&mut rows);
        for account in self.data.accounts() {
            let tree = self.data.tree(account.id);
            let collapsed = self.collapsed(PaneRow::Account(account.id));
            let needs_sign_in = self.data.needs_sign_in(account.id);
            let name = self.data.name(account.id);
            let unread = tree.map_or(0, |tree| tree.collapsed_unread);
            let count = if collapsed {
                counted(CountShown::Unread, unread, 0)
            } else {
                Count::default()
            };
            let mut spoken = vec![name.to_owned()];
            if name != account.address {
                spoken.push(account.address.clone());
            }
            spoken.push(provider(account.kind).to_owned());
            if needs_sign_in {
                let words = if self.data.has_password(account.id) {
                    "needs a new password"
                } else {
                    "needs you to sign in again"
                };
                spoken.push(words.to_owned());
            }
            spoken.extend(count.spoken.clone());
            rows.push(Row {
                name: name.to_owned(),
                provider: provider(account.kind),
                expandable: true,
                expanded: !collapsed,
                needs_sign_in,
                account: Some(account.id),
                ..row(Key::Account(account.id), count, spoken.join(", "))
            });
            if collapsed {
                continue;
            }
            match tree {
                Some(tree) if !tree.rows.is_empty() => {
                    self.add_folders(tree, &mut rows);
                    self.add_labels(account.id, &mut rows);
                }
                _ => rows.push(Row {
                    account: Some(account.id),
                    ..row(
                        Key::Loading(account.id),
                        Count::default(),
                        "Getting your folders…".to_owned(),
                    )
                }),
            }
        }
        // One row is the open one: the one that was opened, or while that is not shown (a
        // favourite that was removed), another of the same list.
        let same = |row: &Row| {
            let scope = self.open.and_then(Key::scope);
            scope.is_some() && row.key.scope() == scope
        };
        let open = if self.outbox_shown {
            Some(Key::Outbox)
        } else {
            self.open
        };
        let current = rows
            .iter()
            .position(|row| Some(row.key) == open)
            .or_else(|| rows.iter().position(same));
        if let Some(row) = current.and_then(|at| rows.get_mut(at)) {
            row.current = true;
        }
        rows
    }

    fn add_favourites(&self, rows: &mut Vec<Row>) {
        let Some(favourites) = self.data.favourites() else {
            return;
        };
        if self.data.accounts().is_empty() {
            return;
        }
        let counts = favourites.counts;
        for (key, name, shown, count) in [
            (
                Key::AllInboxes,
                "All inboxes",
                CountShown::Unread,
                counts.all_inboxes_unread,
            ),
            (Key::Flagged, "Flagged", CountShown::Total, counts.flagged),
            (Key::Drafts, "Drafts", CountShown::Total, counts.drafts),
        ] {
            let count = counted(shown, count, count);
            rows.push(named(key, name, count));
        }
        let (all, needing) = self.outbox;
        if all > 0 {
            let all = u32::try_from(all).unwrap_or(u32::MAX);
            let mut row = named(Key::Outbox, "Outbox", counted(CountShown::Total, all, all));
            if needing > 0 {
                row.spoken_name = format!("{}, {}", row.spoken_name, words::need_you(needing));
            }
            rows.push(row);
        }
        for folder in &favourites.folders {
            let count = counted(folder.role.count_shown(), folder.unread, folder.total);
            let account = self.data.name(folder.account);
            let mut row = named(Key::Favourite(folder.id), folder.name.as_str(), count);
            // Two accounts' folders of one name are told apart by ear; by eye, they are by the
            // order they were added in and the list's title.
            row.spoken_name = format!("{}, {account}", row.spoken_name);
            row.account = Some(folder.account);
            rows.push(row);
        }
    }

    /// The labels the user wants to see here, nested as at Gmail (DESIGN §3.36).
    fn add_labels(&self, account: AccountId, rows: &mut Vec<Row>) {
        if !self.data.has_labels(account) {
            return;
        }
        let labels: Vec<_> = self
            .data
            .categories(account)
            .iter()
            .filter(|label| label.shown)
            .collect();
        if labels.is_empty() {
            return;
        }
        rows.push(Row {
            account: Some(account),
            ..named(Key::Labels(account), "Labels", Count::default())
        });
        let names: Vec<&str> = labels.iter().map(|label| label.name.as_str()).collect();
        for nested in nest(&names) {
            let label = labels[nested.index];
            let count = counted(CountShown::Unread, label.unread, label.messages);
            rows.push(Row {
                // By ear it is told with what it is in.
                name: nested.name,
                depth: i32::try_from(nested.depth).unwrap_or(i32::MAX),
                colour: category_colour_id(label.colour),
                account: Some(account),
                ..named(Key::Label(label.id), label.name.as_str(), count)
            });
        }
    }

    fn add_folders(&self, tree: &my_mail_core::AccountFolders, rows: &mut Vec<Row>) {
        // Everything deeper than this is under a collapsed folder.
        let mut hidden_below: Option<usize> = None;
        let naming = self.naming.filter(|(account, _)| *account == tree.account);
        // At the top it stands before the user's own folders, else first in its folder.
        let mut top = naming.is_some_and(|(_, parent)| parent.is_none());
        let new = |depth: usize| Row {
            depth: i32::try_from(depth).unwrap_or(i32::MAX),
            account: Some(tree.account),
            ..named(Key::New(tree.account), "New folder", Count::default())
        };
        for folder in &tree.rows {
            if top && folder.depth == 0 && folder.role == FolderRole::Regular {
                rows.push(new(0));
                top = false;
            }
            if hidden_below.is_some_and(|depth| folder.depth > depth) {
                continue;
            }
            let collapsed = folder.has_children && self.collapsed(PaneRow::Folder(folder.id));
            hidden_below = collapsed.then_some(folder.depth);
            let count = counted(folder.role.count_shown(), folder.unread, folder.total);
            rows.push(Row {
                depth: i32::try_from(folder.depth).unwrap_or(i32::MAX),
                expandable: folder.has_children,
                expanded: folder.has_children && !collapsed,
                account: Some(tree.account),
                ..named(Key::Folder(folder.id), folder.name.as_str(), count)
            });
            if naming.is_some_and(|(_, parent)| parent == Some(folder.id)) {
                rows.push(new(folder.depth + 1));
            }
        }
        if top {
            rows.push(new(0));
        }
    }
}

/// A count as a row shows and says it.
#[derive(Debug, Clone, Default)]
struct Count {
    shown: String,
    unread: bool,
    spoken: Option<String>,
}

fn counted(shown: CountShown, unread: u32, total: u32) -> Count {
    let (count, is_unread) = match shown {
        CountShown::Unread => (unread, true),
        CountShown::Total => (total, false),
        CountShown::None => (0, false),
    };
    if count == 0 {
        return Count::default();
    }
    let spoken = match (is_unread, count) {
        (true, count) => format!("{count} unread"),
        (false, 1) => "1 message".to_owned(),
        (false, count) => format!("{count} messages"),
    };
    Count {
        shown: count.to_string(),
        unread: is_unread,
        spoken: Some(spoken),
    }
}

fn row(key: Key, count: Count, spoken_name: String) -> Row {
    Row {
        key,
        kind: key.kind(),
        name: String::new(),
        provider: "",
        colour: "",
        depth: 0,
        count: count.shown,
        count_unread: count.unread,
        expandable: false,
        expanded: false,
        needs_sign_in: false,
        current: false,
        spoken_name,
        account: None,
    }
}

fn named(key: Key, name: &str, count: Count) -> Row {
    let spoken = match &count.spoken {
        Some(count) => format!("{name}, {count}"),
        None => name.to_owned(),
    };
    Row {
        name: name.to_owned(),
        ..row(key, count, spoken)
    }
}

/// The steps that turn `old` into `new`, to be made in order.
pub(crate) fn plan(old: &[Row], new: &[Row]) -> Vec<Step> {
    let keys = |rows: &[Row]| rows.iter().map(|row| row.key).collect::<Vec<_>>();
    let kept = common(&keys(old), &keys(new));
    let mut steps = Vec::new();
    // From the end, so that the places before stay right.
    let (mut from, mut to) = (old.len(), new.len());
    for pair in kept.iter().rev().map(Some).chain([None]) {
        let (old_from, new_from) = pair.map_or((0, 0), |(old, new)| (old + 1, new + 1));
        if from > old_from {
            steps.push(Step::Remove {
                first: old_from,
                count: from - old_from,
            });
        }
        if to > new_from {
            steps.push(Step::Insert {
                first: old_from,
                rows: new[new_from..to].to_vec(),
            });
        }
        if let Some((old_at, new_at)) = pair {
            if old[*old_at] != new[*new_at] {
                steps.push(Step::Change {
                    at: *old_at,
                    row: new[*new_at].clone(),
                });
            }
            (from, to) = (*old_at, *new_at);
        }
    }
    steps
}

/// The row `row` is under: the folder, the label or the account before it, one level up.
pub(crate) fn parent(rows: &[Row], row: usize) -> Option<usize> {
    let this = rows.get(row)?;
    let above = rows[..row].iter().enumerate().rev();
    match this.key {
        Key::Folder(_) | Key::Label(_) | Key::Loading(_) | Key::New(_) => above
            .take_while(|(_, other)| other.account == this.account)
            .find(|(_, other)| match other.key {
                Key::Account(_) => true,
                Key::Folder(_) if matches!(this.key, Key::Label(_)) => false,
                Key::Folder(_) | Key::Label(_) => other.depth < this.depth,
                _ => false,
            })
            .map(|(at, _)| at),
        _ => None,
    }
}

/// The next row the keys can stand on, from `row` (which may be just outside) by `step`.
pub(crate) fn next(rows: &[Row], row: i32, step: i32) -> Option<usize> {
    if step == 0 {
        return None;
    }
    let mut at = row.checked_add(step.signum())?;
    loop {
        let index = usize::try_from(at).ok()?;
        if !matches!(rows.get(index)?.key, Key::Loading(_) | Key::Labels(_)) {
            return Some(index);
        }
        at += step.signum();
    }
}

#[cfg(test)]
mod tests {
    use my_mail_core::{
        AccountKind, AccountSummary, Activity, FavouriteFolder, FolderRole, FolderRow,
    };

    use super::super::mail_data::tests::{
        account, activity, favourites, folder, folder_id, label, labels_of, sync, tree,
    };
    use super::*;

    struct Pane {
        view: FoldersView,
        work: AccountSummary,
        home: AccountSummary,
    }

    fn work_folders() -> Vec<FolderRow> {
        vec![
            folder(1, "Inbox", FolderRole::Inbox, 7),
            folder(2, "Drafts", FolderRole::Drafts, 0),
            folder(3, "Sent Items", FolderRole::SentItems, 5),
            FolderRow {
                has_children: true,
                ..folder(4, "Projects", FolderRole::Regular, 2)
            },
            FolderRow {
                depth: 1,
                has_children: true,
                ..folder(5, "Atlas", FolderRole::Regular, 0)
            },
            FolderRow {
                depth: 2,
                ..folder(6, "Deep", FolderRole::Regular, 0)
            },
            folder(7, "Receipts", FolderRole::Regular, 0),
        ]
    }

    fn pane() -> Pane {
        let work = account(AccountKind::WorkOrSchool, "alex.morgan@example.com");
        let home = account(AccountKind::Personal, "alex@example.org");
        let mut view = FoldersView::default();
        view.apply(&Event::Accounts(vec![work.clone(), home.clone()]));
        view.apply(&tree(&work, work_folders()));
        view.apply(&tree(
            &home,
            vec![folder(20, "Inbox", FolderRole::Inbox, 3)],
        ));
        view.apply(&favourites(Vec::new()));
        Pane { view, work, home }
    }

    fn names(rows: &[Row]) -> Vec<&str> {
        rows.iter()
            .map(|row| {
                if row.name.is_empty() {
                    row.kind
                } else {
                    &row.name
                }
            })
            .collect()
    }

    /// Replays `steps` the way the model does.
    fn replay(rows: &mut Vec<Row>, steps: Vec<Step>) {
        for step in steps {
            match step {
                Step::Remove { first, count } => {
                    rows.drain(first..first + count);
                }
                Step::Insert { first, rows: new } => {
                    rows.splice(first..first, new);
                }
                Step::Change { at, row } => rows[at] = row,
            }
        }
    }

    #[test]
    fn favourites_then_each_account_with_its_folders() {
        let pane = pane();
        let rows = pane.view.rows();
        assert_eq!(
            names(&rows),
            [
                "All inboxes",
                "Flagged",
                "Drafts",
                "Work",
                "Inbox",
                "Drafts",
                "Sent Items",
                "Projects",
                "Atlas",
                "Deep",
                "Receipts",
                "Personal",
                "Inbox"
            ]
        );
        let shown: Vec<(&str, bool)> = rows
            .iter()
            .map(|row| (row.count.as_str(), row.count_unread))
            .collect();
        assert_eq!(shown[0], ("10", true));
        assert_eq!(shown[1], ("4", false));
        assert_eq!(shown[4], ("7", true));
        assert_eq!(shown[5], ("2", false), "the total of Drafts");
        assert_eq!(shown[6], ("", false), "Sent Items has none");
        assert_eq!(rows[4].spoken_name, "Inbox, 7 unread");
        assert_eq!(rows[5].spoken_name, "Drafts, 2 messages");
        assert_eq!(rows[6].spoken_name, "Sent Items");
        assert_eq!(
            rows[3].spoken_name,
            "Work, alex.morgan@example.com, Microsoft 365"
        );
        assert_eq!(rows[3].provider, "Microsoft 365");
        assert_eq!(rows[11].provider, "Outlook.com");
        assert_eq!(rows[9].depth, 2);
    }

    #[test]
    fn the_outbox_has_a_row_while_something_waits() {
        let mut pane = pane();
        assert!(!names(&pane.view.rows()).contains(&"Outbox"));
        pane.view.set_outbox(4, 2);
        let rows = pane.view.rows();
        assert_eq!(
            names(&rows)[..4],
            ["All inboxes", "Flagged", "Drafts", "Outbox"]
        );
        assert_eq!(rows[3].key.scope(), None, "nothing can be dropped on it");
        assert_eq!(pane.view.open_row(rows[3].key), [Effect::OpenOutbox]);
        pane.view.set_outbox_shown(true);
        let rows = pane.view.rows();
        let current: Vec<&str> = (rows.iter().filter(|row| row.current))
            .map(|row| row.name.as_str())
            .collect();
        assert_eq!(current, ["Outbox"], "it is the one that is open");
        pane.view.set_outbox(0, 0);
        assert!(!names(&pane.view.rows()).contains(&"Outbox"));
    }

    #[test]
    fn the_first_accounts_inbox_opens_by_itself() {
        let work = account(AccountKind::WorkOrSchool, "alex.morgan@example.com");
        let home = account(AccountKind::Personal, "alex@example.org");
        let mut view = FoldersView::default();
        assert_eq!(
            view.apply(&Event::Accounts(vec![work.clone(), home.clone()])),
            []
        );
        // The second account's folders come first: the first's are on their way.
        let home_tree = tree(&home, vec![folder(20, "Inbox", FolderRole::Inbox, 3)]);
        assert_eq!(view.apply(&home_tree), []);
        // The first has none stored yet: the second's Inbox opens rather than nothing.
        assert_eq!(
            view.apply(&tree(&work, Vec::new())),
            [
                Effect::Open(ListScope::Folder(folder_id(20))),
                Effect::Reveal
            ]
        );
        // And stays when the first's arrive.
        assert_eq!(view.apply(&tree(&work, work_folders())), []);
        assert_eq!(view.rows().iter().filter(|row| row.current).count(), 1);
    }

    #[test]
    fn an_added_accounts_inbox_opens_when_its_folders_come() {
        let mut pane = pane();
        let new = account(AccountKind::Personal, "sam@example.net");
        let accounts = vec![pane.work.clone(), pane.home.clone(), new.clone()];
        pane.view.apply(&Event::Accounts(accounts));
        assert_eq!(pane.view.show_account(new.id), []);
        pane.view.apply(&tree(&new, Vec::new()));
        let theirs = tree(&new, vec![folder(30, "Inbox", FolderRole::Inbox, 0)]);
        let opened = [
            Effect::Open(ListScope::Folder(folder_id(30))),
            Effect::Reveal,
        ];
        assert_eq!(pane.view.apply(&theirs), opened);
        assert_eq!(pane.view.apply(&theirs), [], "once");
        // One that is here already, collapsed: it is expanded too.
        pane.view.set_expanded(Key::Account(pane.home.id), false);
        let effects = pane.view.show_account(pane.home.id);
        assert_eq!(effects.len(), 3);
        assert_eq!(effects[1], Effect::Open(ListScope::Folder(folder_id(20))));
        assert!(pane.view.rows().iter().any(|row| row.current));
        // The user opened something meanwhile: it stays.
        let late = account(AccountKind::Personal, "kim@example.net");
        let accounts = vec![pane.work.clone(), pane.home.clone(), late.clone()];
        pane.view.apply(&Event::Accounts(accounts));
        pane.view.show_account(late.id);
        pane.view.open_row(Key::Flagged);
        let theirs = tree(&late, vec![folder(40, "Inbox", FolderRole::Inbox, 0)]);
        assert_eq!(pane.view.apply(&theirs), []);
    }

    #[test]
    fn an_account_without_folders_yet_shows_placeholders() {
        let mut pane = pane();
        pane.view.apply(&tree(&pane.home, Vec::new()));
        let rows = pane.view.rows();
        let last = rows.last().unwrap();
        assert_eq!(last.kind, "loading");
        assert_eq!(last.key.scope(), None);
        let last = i32::try_from(rows.len()).unwrap() - 1;
        assert_eq!(next(&rows, last - 1, 1), None, "the keys pass over it");
        assert_eq!(next(&rows, last + 1, -1), Some(rows.len() - 2));
        assert_eq!(next(&rows, -1, 1), Some(0));
        assert_eq!(next(&rows, 0, -1), None);
        assert_eq!(next(&rows, 3, 0), None);
        assert_eq!(next(&rows, i32::MAX, 1), None);
        assert_eq!(parent(&rows, rows.len() - 1), Some(rows.len() - 2));
    }

    #[test]
    fn collapsing_hides_everything_under_a_row_at_once() {
        let mut pane = pane();
        let projects = Key::Folder(folder_id(4));
        assert_eq!(
            pane.view.set_expanded(projects, false),
            [Effect::Send(MailCommand::SetCollapsed {
                row: PaneRow::Folder(folder_id(4)),
                collapsed: true
            })]
        );
        assert_eq!(
            names(&pane.view.rows())[7..],
            ["Projects", "Receipts", "Personal", "Inbox"]
        );
        assert_eq!(pane.view.set_expanded(projects, false), [], "it is already");
        assert_eq!(
            pane.view.set_expanded(Key::Folder(folder_id(1)), false),
            [],
            "nothing is under it"
        );
        assert_eq!(pane.view.set_expanded(Key::Flagged, true), []);
        // A collapsed account counts its Inbox.
        pane.view.set_expanded(Key::Account(pane.work.id), false);
        let rows = pane.view.rows();
        assert_eq!(rows[3].count, "7");
        assert_eq!(
            rows[3].spoken_name,
            "Work, alex.morgan@example.com, Microsoft 365, 7 unread"
        );
        assert_eq!(rows[4].name, "Personal");
        assert!(rows.iter().all(|row| !row.current), "Inbox is not shown");
    }

    #[test]
    fn an_answer_that_was_on_its_way_does_not_turn_a_row_back() {
        let mut pane = pane();
        let account = Key::Account(pane.work.id);
        pane.view.set_expanded(account, false);
        // Counts, written before the core heard of the click.
        pane.view.apply(&tree(&pane.work, work_folders()));
        assert!(!pane.view.rows()[3].expanded);
        // The core says the same now: its word counts from here on.
        let mut kept = tree(&pane.work, work_folders());
        if let Event::Mail(MailEvent::Folders(tree)) = &mut kept {
            tree.collapsed = true;
        }
        pane.view.apply(&kept);
        assert!(!pane.view.rows()[3].expanded);
        pane.view.apply(&tree(&pane.work, work_folders()));
        assert!(pane.view.rows()[3].expanded);
        // It could not be kept: the core says so twice, and the row goes back.
        pane.view.set_expanded(account, false);
        pane.view.apply(&tree(&pane.work, work_folders()));
        pane.view.apply(&tree(&pane.work, work_folders()));
        assert!(pane.view.rows()[3].expanded);
    }

    #[test]
    fn a_folder_can_be_a_favourite_the_three_always_are() {
        let mut pane = pane();
        let receipts = Key::Folder(folder_id(7));
        for key in [Key::AllInboxes, Key::Flagged, Key::Drafts] {
            assert_eq!(pane.view.favourite_action(key), "");
            assert_eq!(pane.view.set_favourite(key, false), []);
        }
        assert_eq!(pane.view.favourite_action(Key::Account(pane.work.id)), "");
        assert_eq!(pane.view.favourite_action(receipts), "add");
        assert_eq!(pane.view.set_favourite(receipts, false), [], "it is none");
        assert_eq!(
            pane.view.set_favourite(receipts, true),
            [Effect::Send(MailCommand::SetFavourite {
                folder: folder_id(7),
                favourite: true
            })]
        );
        pane.view.apply(&favourites(vec![FavouriteFolder {
            id: folder_id(7),
            account: pane.work.id,
            name: my_mail_core::FolderName::new("Receipts"),
            role: FolderRole::Regular,
            unread: 1,
            total: 3,
        }]));
        let rows = pane.view.rows();
        assert_eq!(rows[3].name, "Receipts");
        assert_eq!(rows[3].kind, "favourite");
        assert_eq!(rows[3].spoken_name, "Receipts, 1 unread, Work");
        assert_eq!(pane.view.favourite_action(receipts), "remove");
        assert_eq!(pane.view.favourite_action(rows[3].key), "remove");
        // Opened as a favourite, it is the favourite that is current; without it, the folder.
        assert_eq!(
            pane.view.open_row(rows[3].key),
            [Effect::Open(ListScope::Folder(folder_id(7)))]
        );
        assert!(pane.view.rows()[3].current);
        pane.view.apply(&favourites(Vec::new()));
        let rows = pane.view.rows();
        let current: Vec<&Row> = rows.iter().filter(|row| row.current).collect();
        assert_eq!(current.len(), 1);
        assert_eq!(current[0].key, receipts);
    }

    #[test]
    fn when_the_open_folder_goes_an_inbox_opens() {
        let mut pane = pane();
        pane.view.open_row(Key::Folder(folder_id(7)));
        let mut fewer = work_folders();
        fewer.pop();
        assert_eq!(
            pane.view.apply(&tree(&pane.work, fewer)),
            [
                Effect::Open(ListScope::Folder(folder_id(1))),
                Effect::Reveal
            ]
        );
        // The account goes with everything: the other's Inbox.
        assert_eq!(
            pane.view.apply(&Event::Accounts(vec![pane.home.clone()])),
            [
                Effect::Open(ListScope::Folder(folder_id(20))),
                Effect::Reveal
            ]
        );
        // The list's own word that it closed, after another was opened, changes nothing.
        assert_eq!(
            pane.view.closed(ListScope::Folder(folder_id(1))),
            [],
            "that is not the open one"
        );
        assert_eq!(
            pane.view.closed(ListScope::Folder(folder_id(20))).len(),
            2,
            "it is opened again"
        );
        assert_eq!(pane.view.apply(&Event::Accounts(Vec::new())), []);
        assert_eq!(pane.view.rows(), [] as [Row; 0]);
    }

    #[test]
    fn a_notification_shows_the_inbox_its_mail_came_to() {
        let mut pane = pane();
        let (work, home) = (pane.work.id, pane.home.id);
        let inbox = |id: i64| Effect::Open(ListScope::Folder(folder_id(id)));
        // Another account's Inbox opens, and the keys go to it.
        let opened = pane.view.show_inbox(Some(home));
        assert_eq!(opened, [inbox(20), Effect::Reveal]);
        // It is open: it stays, whatever filter it has goes.
        assert_eq!(pane.view.show_inbox(Some(home)), [inbox(20)]);
        // Mail of several accounts, and then of one: the list that has all of it stays.
        let all = Effect::Open(ListScope::AllInboxes);
        assert_eq!(pane.view.show_inbox(None), [all.clone(), Effect::Reveal]);
        assert_eq!(pane.view.show_inbox(None), std::slice::from_ref(&all));
        assert_eq!(pane.view.show_inbox(Some(work)), [all]);
        // Another folder of the same account does not show it.
        pane.view.open_row(Key::Folder(folder_id(7)));
        assert_eq!(
            pane.view.show_inbox(Some(work)).last(),
            Some(&Effect::Reveal)
        );
        // An account that is gone.
        assert_eq!(pane.view.show_inbox(Some(AccountId::random())), []);
    }

    #[test]
    fn go_to_inbox_stays_in_the_account() {
        let mut pane = pane();
        pane.view.open_row(Key::Folder(folder_id(20)));
        assert_eq!(
            pane.view.go_to_inbox()[0],
            Effect::Open(ListScope::Folder(folder_id(20)))
        );
        pane.view.open_row(Key::Flagged);
        assert_eq!(
            pane.view.go_to_inbox()[0],
            Effect::Open(ListScope::Folder(folder_id(1)))
        );
        assert_eq!(FoldersView::default().go_to_inbox(), []);
        assert_eq!(pane.view.open_row(Key::Account(pane.work.id)), []);
    }

    #[test]
    fn a_broken_sign_in_shows_on_the_account() {
        let mut pane = pane();
        pane.view
            .apply(&sync(&pane.work, activity(Activity::NeedsSignIn)));
        let rows = pane.view.rows();
        assert!(rows[3].needs_sign_in);
        assert!(rows[3].spoken_name.ends_with("needs you to sign in again"));
        assert!(!rows[11].needs_sign_in);
    }

    #[test]
    fn parents_are_one_level_up_in_the_same_account() {
        let rows = pane().view.rows();
        assert_eq!(parent(&rows, 9), Some(8), "Deep is in Atlas");
        assert_eq!(parent(&rows, 8), Some(7));
        assert_eq!(parent(&rows, 10), Some(3), "Receipts is the account's");
        assert_eq!(parent(&rows, 3), None);
        assert_eq!(parent(&rows, 0), None);
        assert_eq!(parent(&rows, 99), None);
    }

    #[test]
    fn changes_are_the_fewest_steps() {
        let mut pane = pane();
        let before = pane.view.rows();
        assert_eq!(plan(&before, &before), []);
        // Another count is one changed row.
        let mut folders = work_folders();
        folders[0].unread = 8;
        pane.view.apply(&tree(&pane.work, folders));
        let after = pane.view.rows();
        assert!(matches!(
            plan(&before, &after).as_slice(),
            [Step::Change { at: 4, .. }]
        ));
        // A collapsed folder is one range gone and a changed row.
        pane.view.set_expanded(Key::Folder(folder_id(4)), false);
        let collapsed = pane.view.rows();
        let steps = plan(&after, &collapsed);
        assert!(
            steps.contains(&Step::Remove { first: 8, count: 2 }),
            "{steps:?}"
        );
        assert_eq!(steps.len(), 2);
        // Whatever the step, the result is the new rows.
        for (from, to) in [
            (&before, &collapsed),
            (&collapsed, &before),
            (&Vec::new(), &before),
            (&before, &Vec::new()),
        ] {
            let mut rows = from.clone();
            let steps = plan(&rows, to);
            replay(&mut rows, steps);
            assert_eq!(&rows, to);
        }
        // Also when accounts change places.
        pane.view
            .apply(&Event::Accounts(vec![pane.home.clone(), pane.work.clone()]));
        let swapped = pane.view.rows();
        let mut rows = collapsed.clone();
        let steps = plan(&rows, &swapped);
        replay(&mut rows, steps);
        assert_eq!(rows, swapped);
    }

    #[test]
    fn a_new_folder_has_a_row_while_it_is_named() {
        let work = account(AccountKind::WorkOrSchool, "alex.morgan@example.com");
        let mut view = FoldersView::default();
        view.apply(&Event::Accounts(vec![work.clone()]));
        let nested = FolderRow {
            depth: 1,
            ..folder(4, "Q4 reports", FolderRole::Regular, 0)
        };
        let parent = FolderRow {
            has_children: true,
            collapsed: true,
            ..folder(3, "Projects", FolderRole::Regular, 0)
        };
        view.apply(&tree(
            &work,
            vec![
                folder(1, "Inbox", FolderRole::Inbox, 0),
                folder(2, "Clients", FolderRole::Regular, 0),
                parent,
                nested,
            ],
        ));
        let keys = |view: &FoldersView| {
            let rows = view.rows();
            rows.iter()
                .map(|row| (row.key, row.depth))
                .collect::<Vec<_>>()
        };
        view.name_new(work.id, None);
        assert_eq!(
            keys(&view)[2],
            (Key::New(work.id), 0),
            "before the user's own"
        );
        let effects = view.name_new(work.id, Some(folder_id(3)));
        assert_eq!(effects.len(), 1, "the folder is expanded");
        assert_eq!(keys(&view)[4], (Key::New(work.id), 1));
        assert_eq!(parent_key(&view, 4), Some(Key::Folder(folder_id(3))));
        view.end_naming();
        assert!(!keys(&view).contains(&(Key::New(work.id), 1)));
        // A hidden folder is shown with everything it is under.
        view.set_expanded(Key::Folder(folder_id(3)), false);
        assert!(!keys(&view).contains(&(Key::Folder(folder_id(4)), 1)));
        let effects = view.show_folder(folder_id(4));
        assert!(effects.contains(&Effect::Open(ListScope::Folder(folder_id(4)))));
        assert!(keys(&view).contains(&(Key::Folder(folder_id(4)), 1)));
        assert_eq!(view.show_folder(folder_id(99)), Vec::new());
    }

    fn parent_key(view: &FoldersView, row: usize) -> Option<Key> {
        let rows = view.rows();
        parent(&rows, row).map(|at| rows[at].key)
    }

    /// The home account is at Gmail: Travel with Norway in it, Receipts is hidden.
    fn with_labels() -> Pane {
        let mut pane = pane();
        let mut norway = label(33, "Travel/Norway", true);
        norway.unread = 4;
        norway.colour = my_mail_core::CategoryColour::preset(0).expect("a preset");
        let labels = vec![
            label(31, "Travel", true),
            label(32, "Receipts", false),
            norway,
        ];
        pane.view.apply(&labels_of(pane.home.id, labels));
        pane
    }

    fn label_key(id: i64) -> Key {
        Key::Label(LabelId::from_raw(id).expect("a label's id"))
    }

    #[test]
    fn labels_are_listed_under_their_account_s_folders() {
        let mut pane = with_labels();
        let rows = pane.view.rows();
        let at = rows.len() - 4;
        assert_eq!(names(&rows[at..]), ["Inbox", "Labels", "Travel", "Norway"]);
        let kinds: Vec<_> = rows[at..].iter().map(|row| (row.kind, row.depth)).collect();
        assert_eq!(
            kinds,
            [("folder", 0), ("heading", 0), ("label", 0), ("label", 1)]
        );
        let norway = &rows[at + 3];
        assert_eq!((norway.count.as_str(), norway.count_unread), ("4", true));
        assert_eq!(norway.spoken_name, "Travel/Norway, 4 unread");
        assert_eq!((rows[at + 2].colour, norway.colour), ("", "red"));
        assert!(
            rows.iter()
                .all(|row| row.account != Some(pane.work.id) || row.kind != "label")
        );

        // The heading is no place to stop at.
        let next = |row: usize, step| next(&rows, i32::try_from(row).unwrap(), step);
        assert_eq!(next(at, 1), Some(at + 2));
        assert_eq!(next(at + 2, -1), Some(at));
        assert_eq!(parent(&rows, at + 3), Some(at + 2));
        let home = rows
            .iter()
            .position(|row| row.key == Key::Account(pane.home.id));
        assert_eq!(parent(&rows, at + 2), home);
        assert_eq!(pane.view.open_row(Key::Labels(pane.home.id)), []);

        // Closed, or with none to show, there is no heading either.
        pane.view.set_expanded(Key::Account(pane.home.id), false);
        assert_eq!(names(&pane.view.rows()).last(), Some(&"Personal"));
        pane.view.set_expanded(Key::Account(pane.home.id), true);
        pane.view
            .apply(&labels_of(pane.home.id, vec![label(32, "Receipts", false)]));
        assert!(!names(&pane.view.rows()).contains(&"Labels"));
    }

    #[test]
    fn a_label_opens_and_its_list_goes_with_it() {
        let mut pane = with_labels();
        let label_33 = LabelId::from_raw(33).expect("a label's id");
        pane.view.set_expanded(Key::Account(pane.home.id), false);
        let effects = pane.view.show_label(label_33);
        assert!(
            effects.contains(&Effect::Open(ListScope::Label(label_33))),
            "{effects:?}"
        );
        assert!(effects.contains(&Effect::Reveal));
        let rows = pane.view.rows();
        let current: Vec<_> = rows.iter().filter(|row| row.current).collect();
        assert_eq!(current[0].key, label_key(33));
        // The Inbox of the account it is of.
        let effects = pane.view.go_to_inbox();
        assert!(
            effects.contains(&Effect::Open(ListScope::Folder(folder_id(20)))),
            "{effects:?}"
        );
        // One that has no row is opened all the same, and nothing is scrolled to.
        let hidden = LabelId::from_raw(32).expect("a label's id");
        let effects = pane.view.show_label(hidden);
        assert!(effects.contains(&Effect::Open(ListScope::Label(hidden))));
        assert!(!effects.contains(&Effect::Reveal));
        assert_eq!(
            pane.view.show_label(LabelId::from_raw(99).expect("an id")),
            []
        );
        // Deleted: something else is opened.
        let effects = pane
            .view
            .apply(&labels_of(pane.home.id, vec![label(31, "Travel", true)]));
        assert_ne!(effects, [], "its list is gone");
        assert!(pane.view.rows().iter().all(|row| row.key != label_key(32)));
    }
}
