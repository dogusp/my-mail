//! Which contacts there are to choose from, at the left (DESIGN §3.37): everybody, the favourites, those one wrote to, and for each account
//! its contacts, its groups and its company's directory. Plain Rust, tested without Qt.

use std::collections::BTreeSet;

use my_mail_core::AccountId;
use my_mail_core::commands::{KeyPlace, place_key};
use my_mail_core::contacts::{
    Access, ContactGroupId, ContactsCommand, ContactsEvent, Deed, Directory, Pane, PaneAccount,
    ShownGroup,
};

use super::contacts_doing::{Does, NewContact};
use super::contacts_text::{MenuLine, number, people, sign, spoken, spoken_sign, worth_a_sign};
use super::contacts_view::{Spot, account_of};
use super::mail_data::{MailData, provider};

/// A row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // one flag per role
pub(crate) struct Line {
    pub(crate) kind: &'static str,
    pub(crate) name: String,
    pub(crate) provider: String,
    pub(crate) count: String,
    pub(crate) icon: &'static str,
    pub(crate) current: bool,
    pub(crate) expandable: bool,
    pub(crate) expanded: bool,
    pub(crate) sign: &'static str,
    pub(crate) is_loading: bool,
    pub(crate) read_only: bool,
    pub(crate) needs_sign_in: bool,
    pub(crate) spoken_name: String,
    /// What a press on it chooses; an account has nothing of its own.
    at: At,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    Spot(Spot),
    Account(AccountId),
}

impl Default for At {
    fn default() -> Self {
        Self::Spot(Spot::Everybody)
    }
}

/// What the object shows besides the rows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) edit_row: i32,
    pub(crate) edit_text: String,
    pub(crate) edit_problem: String,
    pub(crate) menu: Vec<MenuLine>,
}

/// The left pane.
#[derive(Debug, Default)]
pub(crate) struct PaneView {
    pane: Pane,
    data: MailData,
    current: Spot,
    /// The accounts whose rows are folded away.
    closed: BTreeSet<AccountId>,
    /// The group whose name is typed anew.
    editing: Option<ContactGroupId>,
    problem: String,
    menu: Vec<MenuLine>,
    about: Option<ContactGroupId>,
    effects: Vec<Does>,
}

impl PaneView {
    pub(crate) fn take_effects(&mut self) -> Vec<Does> {
        std::mem::take(&mut self.effects)
    }

    pub(crate) fn apply(&mut self, event: &ContactsEvent) {
        let ContactsEvent::Pane(pane) = event else {
            return;
        };
        self.pane = (**pane).clone();
        if self
            .editing
            .is_some_and(|group| self.group(group).is_none())
        {
            self.cancel_name();
        }
        // What was chosen is not there any more, or not shown.
        let is_there = match self.current {
            Spot::Group(group) => self.group(group).is_some(),
            Spot::Contacts(account) => self.shown().any(|known| known.account == account),
            Spot::Directory(account) => self
                .shown()
                .any(|known| known.account == account && known.directory != Directory::None),
            _ => true,
        };
        if !is_there {
            self.go(Spot::Everybody);
        }
    }

    /// The accounts are called something else, or need another sign-in.
    pub(crate) fn set_data(&mut self, data: &MailData) {
        self.data.clone_from(data);
    }

    /// In the order of the mail's folders, also when an account was moved a moment ago and the core hasn't told the pane again.
    fn shown(&self) -> impl Iterator<Item = &PaneAccount> {
        let mut accounts: Vec<&PaneAccount> = self.pane.accounts.iter().collect();
        let order = self.data.accounts();
        accounts.sort_by_key(|known| order.iter().position(|one| one.id == known.account));
        accounts
            .into_iter()
            .filter(|known| known.access == Access::Here && known.is_shown)
    }

    fn group(&self, group: ContactGroupId) -> Option<&ShownGroup> {
        self.shown()
            .flat_map(|known| &known.groups)
            .find(|one| one.id == group)
    }

    fn go(&mut self, spot: Spot) {
        self.current = spot;
        self.effects.push(Does::Go(spot));
    }

    pub(crate) fn lines(&self) -> Vec<Line> {
        let mut lines = vec![
            self.line("all", "All contacts", self.pane.all, Spot::Everybody),
            self.line(
                "favourites",
                "Favourites",
                self.pane.favourites,
                Spot::Favourites,
            ),
            self.line(
                "unsaved",
                "Written to, not saved",
                self.pane.unsaved,
                Spot::Unsaved,
            ),
        ];
        for known in self.shown() {
            let account = known.account;
            let expanded = !self.closed.contains(&account);
            let needs_sign_in = self.data.needs_sign_in(account);
            let waits = if waiting(known) > 0 { "offline" } else { "" };
            let name = self.data.name(account).to_owned();
            let told = [
                name.as_str(),
                if needs_sign_in {
                    "needs you to sign in again"
                } else {
                    ""
                },
                if known.is_loading {
                    "getting the contacts"
                } else {
                    ""
                },
                if waits.is_empty() {
                    ""
                } else {
                    "changes are waiting to be saved"
                },
            ];
            lines.push(Line {
                kind: "account",
                provider: self
                    .data
                    .account(account)
                    .map(|one| provider(one.kind).to_owned())
                    .unwrap_or_default(),
                expandable: true,
                expanded,
                sign: waits,
                is_loading: known.is_loading,
                needs_sign_in,
                spoken_name: spoken(&told),
                name,
                at: At::Account(account),
                ..Line::default()
            });
            if !expanded {
                continue;
            }
            let has_rights = |place: &my_mail_core::contacts::Place| {
                place.rights.add || place.rights.change || place.rights.delete
            };
            let read_only = !known.places.is_empty() && !known.places.iter().any(has_rights);
            let mut contacts = self.line(
                "contacts",
                "Contacts",
                known.people,
                Spot::Contacts(account),
            );
            if read_only {
                contacts.read_only = true;
                contacts.spoken_name.push_str(", can only be read");
            }
            lines.push(contacts);
            let is_stuck = waiting(known) > 0;
            lines.extend(known.groups.iter().map(|group| Line {
                icon: "people",
                sign: sign(worth_a_sign(group.waits, is_stuck)),
                spoken_name: spoken(&[
                    "Group",
                    &group.name,
                    &people(group.people),
                    spoken_sign(worth_a_sign(group.waits, is_stuck)),
                ]),
                ..self.line("group", &group.name, group.people, Spot::Group(group.id))
            }));
            if let Directory::Here { name, .. } = &known.directory {
                lines.push(Line {
                    icon: "search",
                    count: String::new(),
                    spoken_name: format!("Directory, {name}"),
                    ..self.line("directory", name, 0, Spot::Directory(account))
                });
            }
        }
        lines
    }

    fn line(&self, kind: &'static str, name: &str, count: u32, spot: Spot) -> Line {
        Line {
            kind,
            name: name.to_owned(),
            count: number(count),
            current: self.current == spot,
            spoken_name: format!("{name}, {}", number(count)),
            at: At::Spot(spot),
            ..Line::default()
        }
    }

    pub(crate) fn face(&self) -> Face {
        let lines = self.lines();
        let is_it = |line: &Line| {
            self.editing
                .is_some_and(|group| line.at == At::Spot(Spot::Group(group)))
        };
        let row = lines.iter().position(is_it);
        Face {
            edit_row: row.and_then(|row| i32::try_from(row).ok()).unwrap_or(-1),
            edit_text: self
                .editing
                .and_then(|group| self.group(group))
                .map(|group| group.name.clone())
                .unwrap_or_default(),
            edit_problem: self.problem.clone(),
            menu: self.menu.clone(),
        }
    }

    // ----- What the user does -----

    fn at(&self, row: i32) -> Option<At> {
        let lines = self.lines();
        lines.get(usize::try_from(row).ok()?).map(|line| line.at)
    }

    fn group_at(&self, row: i32) -> Option<ContactGroupId> {
        match self.at(row)? {
            At::Spot(Spot::Group(group)) => Some(group),
            _ => None,
        }
    }

    pub(crate) fn choose(&mut self, row: i32) {
        match self.at(row) {
            Some(At::Spot(spot)) => self.go(spot),
            Some(At::Account(account)) => self.fold(account, !self.closed.contains(&account)),
            None => {}
        }
    }

    /// From another place: everybody, so that whoever is looked for is among them.
    pub(crate) fn show_all(&mut self) {
        self.current = Spot::Everybody;
    }

    /// From another place: this group.
    pub(crate) fn show_group(&mut self, group: ContactGroupId) {
        self.current = Spot::Group(group);
    }

    pub(crate) fn set_expanded(&mut self, row: i32, open: bool) {
        if let Some(At::Account(account)) = self.at(row) {
            self.fold(account, !open);
        }
    }

    fn fold(&mut self, account: AccountId, closed: bool) {
        if closed {
            self.closed.insert(account);
        } else {
            self.closed.remove(&account);
        }
    }

    pub(crate) fn open_menu(&mut self, row: i32) {
        self.about = self.group_at(row);
        let own = |id| place_key(KeyPlace::Contacts, id);
        self.menu = if self.about.is_some() {
            vec![
                MenuLine::new("1", "rename", "Rename", own("edit")),
                MenuLine::new("1", "delete-group", "Delete the group", own("delete")).destructive(),
            ]
        } else {
            Vec::new()
        };
    }

    pub(crate) fn run_menu(&mut self, command: &str) {
        let Some(group) = self.about else {
            return;
        };
        match command {
            "rename" => self.rename_group(group),
            "delete-group" => self.delete(group),
            _ => {}
        }
    }

    pub(crate) fn rename(&mut self, row: i32) {
        if let Some(group) = self.group_at(row) {
            self.rename_group(group);
        }
    }

    /// The name is typed where it stands: its account is unfolded for that.
    pub(crate) fn rename_group(&mut self, group: ContactGroupId) {
        let Some(account) = self.group(group).map(|one| one.account) else {
            return;
        };
        self.closed.remove(&account);
        self.problem.clear();
        self.editing = Some(group);
    }

    pub(crate) fn accept_name(&mut self, text: &str) {
        let Some(group) = self.editing.and_then(|group| self.group(group)).cloned() else {
            return;
        };
        let name = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if name == group.name {
            self.cancel_name();
            return;
        }
        let taken = self
            .shown()
            .filter(|known| known.account == group.account)
            .flat_map(|known| &known.groups)
            .find(|one| one.id != group.id && one.name.to_lowercase() == name.to_lowercase())
            .map(|one| one.name.clone());
        self.problem = match taken {
            _ if name.is_empty() => "Give the group a name.".to_owned(),
            Some(taken) => format!("There is already a group called {taken} here."),
            None => String::new(),
        };
        if self.problem.is_empty() {
            self.editing = None;
            let deed = Deed::RenameGroup {
                group: group.id,
                name,
            };
            self.effects.push(Does::Send(ContactsCommand::Do(deed)));
        }
    }

    pub(crate) fn cancel_name(&mut self) {
        self.editing = None;
        self.problem.clear();
    }

    pub(crate) fn delete_row(&mut self, row: i32) {
        if let Some(group) = self.group_at(row) {
            self.delete(group);
        }
    }

    fn delete(&mut self, group: ContactGroupId) {
        self.effects
            .push(Does::Send(ContactsCommand::Do(Deed::DeleteGroup(group))));
    }

    pub(crate) fn sign_in_again(&mut self, row: i32) {
        if let Some(At::Account(account)) = self.at(row) {
            self.effects.push(Does::SignIn(account));
        }
    }

    pub(crate) fn new_contact(&mut self) {
        let account = account_of(self.current, Some(&self.pane));
        self.effects.push(Does::New(Box::new(NewContact {
            account,
            ..NewContact::default()
        })));
    }
}
/// The changes of an account that can't be saved now. What is only held back for Undo, or on its way, waits for nothing.
pub(crate) fn waiting(account: &PaneAccount) -> u32 {
    if account.trouble.is_some() {
        account.waiting
    } else {
        0
    }
}
