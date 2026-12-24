//! "Which folder is which?" (DESIGN §3.34): what the `FolderRoles` object shows, and what it asks the core for. Plain Rust,
//! tested without Qt.

use my_mail_core::{
    AccountFolders, AccountId, ActionCommand, FolderId, FolderProblem, FolderRole, NamedFolder,
};

use super::actions_text::folder_problem;

/// A role, its words, and the name of a folder made for it.
const ROLES: [(FolderRole, &str, &str); 5] = [
    (FolderRole::SentItems, "Sent mail", "Sent"),
    (FolderRole::Drafts, "Drafts", "Drafts"),
    (FolderRole::DeletedItems, "Deleted mail", "Deleted"),
    (FolderRole::JunkEmail, "Junk", "Junk"),
    (FolderRole::Archive, "Archive", "Archive"),
];

/// A folder that can be chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Offered {
    id: FolderId,
    /// With those it is in: "Work / Sent".
    path: String,
    role: FolderRole,
}

/// One drop-down.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) label: &'static str,
    /// The folders, then "Make a new one: Archive".
    pub(crate) choices: Vec<String>,
    pub(crate) choice: usize,
    pub(crate) problem: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FolderRolesView {
    account: Option<AccountId>,
    folders: Vec<Offered>,
    /// The folder of each role; none makes a new one.
    chosen: [Option<FolderId>; 5],
    /// The core was asked, under this number.
    asked: Option<u64>,
    problem: String,
}

fn offered(tree: &AccountFolders) -> Vec<Offered> {
    let mut above: Vec<&str> = Vec::new();
    let mut folders = Vec::new();
    for row in &tree.rows {
        above.truncate(row.depth);
        above.push(row.name.as_str());
        // Every mailbox has its inbox, and nobody can name it for something else.
        if row.role != FolderRole::Inbox {
            folders.push(Offered {
                id: row.id,
                path: above.join(" / "),
                role: row.role,
            });
        }
    }
    folders
}

impl FolderRolesView {
    /// Asks about the folders of `account`, as soon as there are any.
    pub(crate) fn ask(&mut self, account: AccountId, tree: Option<&AccountFolders>) {
        *self = Self {
            account: Some(account),
            ..Self::default()
        };
        if let Some(tree) = tree {
            self.told(tree);
        }
    }

    /// The core tells an account's folders. What the user chose stays; before that my-mail's guesses are taken.
    pub(crate) fn told(&mut self, tree: &AccountFolders) {
        if self.account != Some(tree.account) || tree.rows.is_empty() {
            return;
        }
        let is_first = self.folders.is_empty();
        let known = std::mem::replace(&mut self.folders, offered(tree));
        for (chosen, (role, _, new)) in self.chosen.iter_mut().zip(ROLES) {
            if is_first {
                let guess = self.folders.iter().find(|folder| folder.role == role);
                *chosen = guess.map(|folder| folder.id);
                continue;
            }
            let is_here = |id: FolderId| self.folders.iter().any(|folder| folder.id == id);
            *chosen = match *chosen {
                Some(id) => is_here(id).then_some(id),
                // The one made for it at the last try: it is not made twice.
                None => self
                    .folders
                    .iter()
                    .filter(|folder| !known.iter().any(|old| old.id == folder.id))
                    .find(|folder| folder.path == new)
                    .map(|folder| folder.id),
            };
        }
    }

    /// The account was removed.
    pub(crate) fn forget(&mut self, is_here: impl Fn(AccountId) -> bool) {
        if self.account.is_some_and(|account| !is_here(account)) {
            *self = Self::default();
        }
    }

    pub(crate) fn is_shown(&self) -> bool {
        self.account.is_some() && !self.folders.is_empty()
    }

    pub(crate) fn is_busy(&self) -> bool {
        self.asked.is_some()
    }

    pub(crate) fn problem(&self) -> &str {
        &self.problem
    }

    pub(crate) fn rows(&self) -> Vec<Row> {
        if !self.is_shown() {
            return Vec::new();
        }
        let rows = self.chosen.iter().zip(ROLES).enumerate();
        rows.map(|(at, (chosen, (_, label, new)))| {
            let mut choices: Vec<String> = self
                .folders
                .iter()
                .map(|folder| folder.path.clone())
                .collect();
            choices.push(format!("Make a new one: {new}"));
            let place = chosen.and_then(|id| self.folders.iter().position(|one| one.id == id));
            let twice = chosen.is_some().then(|| {
                let before = self.chosen[..at].iter().position(|other| other == chosen);
                before.map(|other| format!("This folder is already chosen for {}.", ROLES[other].1))
            });
            Row {
                label,
                choice: place.unwrap_or(self.folders.len()),
                choices,
                problem: twice.flatten().unwrap_or_default(),
            }
        })
        .collect()
    }

    pub(crate) fn can_confirm(&self) -> bool {
        self.is_shown() && !self.is_busy() && self.rows().iter().all(|row| row.problem.is_empty())
    }

    pub(crate) fn choose(&mut self, row: usize, choice: usize) {
        if self.is_busy() || choice > self.folders.len() {
            return;
        }
        if let Some(chosen) = self.chosen.get_mut(row) {
            *chosen = self.folders.get(choice).map(|folder| folder.id);
            self.problem.clear();
        }
    }

    /// "Looks right".
    pub(crate) fn confirm(&mut self, request: u64) -> Option<ActionCommand> {
        let account = self.account.filter(|_| self.can_confirm())?;
        self.asked = Some(request);
        self.problem.clear();
        let folders = self
            .chosen
            .iter()
            .zip(ROLES)
            .map(|(chosen, (role, _, new))| {
                let folder =
                    chosen.map_or_else(|| NamedFolder::New(new.to_owned()), NamedFolder::This);
                (role, folder)
            });
        Some(ActionCommand::NameFolders {
            request,
            account,
            folders: folders.collect(),
        })
    }

    /// The core's answer. True when it is done.
    pub(crate) fn answered(&mut self, request: u64, result: &Result<(), FolderProblem>) -> bool {
        if self.asked != Some(request) {
            return false;
        }
        self.asked = None;
        match result {
            Ok(()) => {
                *self = Self::default();
                true
            }
            Err(FolderProblem::NameTaken) => {
                "A folder with that name is already there. Choose it, or look at the list again."
                    .clone_into(&mut self.problem);
                false
            }
            Err(problem) => {
                self.problem = folder_problem(problem, "");
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use my_mail_core::{AccountKind, Event, FolderRow, MailEvent};

    use super::*;
    use crate::bridge::mail_data::tests::{account, folder, folder_id, tree};

    fn told(event: Event) -> AccountFolders {
        match event {
            Event::Mail(MailEvent::Folders(tree)) => tree,
            other => panic!("folders, not {other:?}"),
        }
    }

    fn rows() -> Vec<FolderRow> {
        let mut inside = folder(3, "Gesendet", FolderRole::SentItems, 0);
        inside.depth = 1;
        vec![
            folder(1, "Inbox", FolderRole::Inbox, 1),
            folder(2, "Work", FolderRole::Regular, 0),
            inside,
            folder(4, "Papierkorb", FolderRole::DeletedItems, 0),
        ]
    }

    fn view() -> (FolderRolesView, AccountFolders) {
        let folders = told(tree(
            &account(AccountKind::MailServer, "club@example.org"),
            rows(),
        ));
        let mut view = FolderRolesView::default();
        view.ask(folders.account, None);
        (view, folders)
    }

    #[test]
    fn it_waits_for_the_folders_and_shows_the_guesses() {
        let (mut view, folders) = view();
        assert!(!view.is_shown() && view.rows().is_empty() && !view.can_confirm());
        view.told(&AccountFolders {
            rows: Vec::new(),
            ..folders.clone()
        });
        assert!(!view.is_shown());
        view.told(&folders);
        assert!(view.is_shown() && view.can_confirm());
        let rows = view.rows();
        let labels: Vec<_> = rows.iter().map(|row| row.label).collect();
        assert_eq!(
            labels,
            ["Sent mail", "Drafts", "Deleted mail", "Junk", "Archive"]
        );
        assert_eq!(
            rows[0].choices,
            [
                "Work",
                "Work / Gesendet",
                "Papierkorb",
                "Make a new one: Sent"
            ]
        );
        let chosen: Vec<_> = rows.iter().map(|row| row.choice).collect();
        assert_eq!(chosen, [1, 3, 2, 3, 3]);
    }

    #[test]
    fn a_folder_has_one_role() {
        let (mut view, folders) = view();
        view.told(&folders);
        view.choose(4, 1);
        assert_eq!(
            view.rows()[4].problem,
            "This folder is already chosen for Sent mail."
        );
        assert!(!view.can_confirm());
        assert_eq!(view.confirm(1), None);
        view.choose(4, 0);
        assert!(view.can_confirm());
        view.choose(4, 99);
        view.choose(9, 0);
        assert_eq!(view.rows()[4].choice, 0);
    }

    #[test]
    fn looks_right_names_all_five() {
        let (mut view, folders) = view();
        view.told(&folders);
        let command = view.confirm(7);
        assert_eq!(
            command,
            Some(ActionCommand::NameFolders {
                request: 7,
                account: folders.account,
                folders: vec![
                    (FolderRole::SentItems, NamedFolder::This(folder_id(3))),
                    (FolderRole::Drafts, NamedFolder::New("Drafts".to_owned())),
                    (FolderRole::DeletedItems, NamedFolder::This(folder_id(4))),
                    (FolderRole::JunkEmail, NamedFolder::New("Junk".to_owned())),
                    (FolderRole::Archive, NamedFolder::New("Archive".to_owned())),
                ],
            })
        );
        assert!(view.is_busy() && view.confirm(8).is_none());
        view.choose(0, 0);
        assert_eq!(view.rows()[0].choice, 1);
        assert!(!view.answered(6, &Ok(())));
        assert!(view.answered(7, &Ok(())));
        assert!(!view.is_shown());
    }

    #[test]
    fn what_was_made_before_a_failure_is_not_made_twice() {
        let (mut view, folders) = view();
        view.told(&folders);
        view.confirm(7);
        assert!(!view.answered(7, &Err(FolderProblem::Gone)));
        assert_eq!(view.problem(), "The folder is gone.");
        let mut more = folders.clone();
        more.rows.push(folder(9, "Drafts", FolderRole::Regular, 0));
        more.rows.retain(|row| row.id != folder_id(4));
        view.told(&more);
        assert_eq!(view.rows()[1].choices[view.rows()[1].choice], "Drafts");
        // The one that is gone would be made anew.
        assert_eq!(view.rows()[2].choice, 3);
        view.confirm(8);
        assert_eq!(view.problem(), "");
        assert!(!view.answered(8, &Err(FolderProblem::NameTaken)));
        assert!(view.problem().starts_with("A folder with that name"));
    }

    #[test]
    fn another_accounts_folders_and_a_removed_account() {
        let (mut view, folders) = view();
        view.told(&told(tree(
            &account(AccountKind::MailServer, "b@example.org"),
            rows(),
        )));
        assert!(!view.is_shown());
        view.ask(folders.account, Some(&folders));
        view.forget(|_| true);
        assert!(view.is_shown());
        view.forget(|_| false);
        assert!(!view.is_shown());
    }
}
