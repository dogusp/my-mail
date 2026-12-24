//! Mail folders: what a server says about a folder, how my-mail keeps it, and the order the folder
//! pane shows a mailbox's folders in (DESIGN §3.1, "Folder pane").
//!
//! A folder's name is the server's, shown as it comes, but cleaned like every untrusted text shown
//! on one line ([`FolderName`]). Names can be personal ("Divorce lawyer"), so their `Debug` output
//! is redacted.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fmt;

use crate::text::clean_line;
use crate::{AccountId, FolderId, ServerId};

/// The role a server gives some folders. Every mailbox has at most one folder of each role but
/// [`FolderRole::Regular`]; the role decides where the folder pane puts it and which count it
/// shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FolderRole {
    /// Where new mail arrives.
    Inbox,
    /// Messages being written.
    Drafts,
    /// Messages sent.
    SentItems,
    /// Messages deleted, until the folder is emptied.
    DeletedItems,
    /// Messages the server took for junk.
    JunkEmail,
    /// Messages archived (Outlook's Archive folder; a mailbox may have none).
    Archive,
    /// A folder the user made, or one of the server's without a role my-mail knows.
    Regular,
}

/// Which count the folder pane shows beside a folder (DESIGN §3.1, "Folder rows").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CountShown {
    /// The unread count, in the accent colour.
    Unread,
    /// The total count, muted.
    Total,
    /// No count.
    None,
}

impl FolderRole {
    /// Where the folder pane puts a folder with this role among its siblings: the well-known
    /// folders first, in Outlook's order (Inbox, Drafts, Sent Items, Archive, Deleted Items, Junk
    /// Email), then every regular folder.
    #[must_use]
    pub const fn rank(self) -> u8 {
        match self {
            Self::Inbox => 0,
            Self::Drafts => 1,
            Self::SentItems => 2,
            Self::Archive => 3,
            Self::DeletedItems => 4,
            Self::JunkEmail => 5,
            Self::Regular => 6,
        }
    }

    /// The count the folder pane shows beside it: unread for the Inbox, Junk Email and the user's
    /// folders; the total for Drafts; none for Sent Items, Archive and Deleted Items.
    #[must_use]
    pub const fn count_shown(self) -> CountShown {
        match self {
            Self::Inbox | Self::JunkEmail | Self::Regular => CountShown::Unread,
            Self::Drafts => CountShown::Total,
            Self::SentItems | Self::Archive | Self::DeletedItems => CountShown::None,
        }
    }
}

/// The longest folder name kept, in characters (Exchange's own limit); a longer one is cut.
pub const MAX_FOLDER_NAME_CHARS: usize = 255;

/// A folder's name as the server gives it, made safe to show on one line: invisible characters
/// removed, controls and line breaks turned into single spaces, trimmed, and cut to
/// [`MAX_FOLDER_NAME_CHARS`]. It may be empty.
#[derive(Clone, PartialEq, Eq, Hash, Default)]
pub struct FolderName(String);

impl FolderName {
    /// Cleans `name` as described on the type.
    #[must_use]
    pub fn new(name: &str) -> Self {
        Self(clean_line(name, MAX_FOLDER_NAME_CHARS))
    }

    /// The name as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The key folders are put in alphabetical order by: the name in lower case.
    #[must_use]
    pub fn sort_key(&self) -> String {
        self.0.to_lowercase()
    }
}

impl fmt::Display for FolderName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl fmt::Debug for FolderName {
    /// Redacted: a folder's name can say something private.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("FolderName(<redacted>)")
    }
}

/// A folder as a server describes it, before my-mail has filed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFolder {
    /// The server's id for it.
    pub server_id: ServerId,
    /// The server's id of the folder it is in; `None` at the top of the mailbox. A parent the
    /// mailbox does not hold (the server's invisible root folder) also puts it at the top.
    pub parent: Option<ServerId>,
    /// Its name.
    pub name: FolderName,
    /// Its role.
    pub role: FolderRole,
    /// How many of its messages are unread, by the server's count.
    pub unread: u32,
    /// How many messages it holds, by the server's count.
    pub total: u32,
    /// The server marks it hidden (Outlook does not show it, nor anything in it).
    pub hidden: bool,
}

/// A folder my-mail holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    /// my-mail's own id for it.
    pub id: FolderId,
    /// The account whose mailbox it is in.
    pub account: AccountId,
    /// The server's id for it.
    pub server_id: ServerId,
    /// The server's id of the folder it is in (see [`RemoteFolder::parent`]).
    pub parent: Option<ServerId>,
    /// Its name.
    pub name: FolderName,
    /// Its role.
    pub role: FolderRole,
    /// How many of its messages are unread, by the server's last count.
    pub unread: u32,
    /// How many messages it holds, by the server's last count.
    pub total: u32,
    /// The server marks it hidden: the folder pane leaves it out with its subfolders, and its
    /// messages are not synchronised.
    pub hidden: bool,
}

/// One line of the folder pane: which folder, how deep, and whether it has folders under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeRow {
    /// The folder's index in the slice given to [`folder_tree`].
    pub index: usize,
    /// How many folders it is under: 0 at the top.
    pub depth: usize,
    /// Whether the rows right after it are its subfolders (it gets a chevron).
    pub has_children: bool,
}

/// The order the folder pane shows `folders` in: every folder once, each followed by its
/// subfolders (depth one more), siblings with a role first in Outlook's order
/// ([`FolderRole::rank`]) and the rest alphabetically ([`FolderName::sort_key`], then the server
/// id, so the order is total).
///
/// A folder's parent is looked up among the folders of the same account; one whose parent is not
/// there is at the top. The parents come from the server, so they are not trusted to form a tree:
/// folders caught in a cycle (`a` in `b` in `a`) are shown too, the cycle cut at its first folder
/// in sibling order, which then sits at the top. Deep nesting is walked without recursion.
/// Hidden folders ([`Folder::hidden`]) are left out with everything under them.
#[must_use]
pub fn folder_tree(folders: &[Folder]) -> Vec<TreeRow> {
    let position: HashMap<(AccountId, &ServerId), usize> = folders
        .iter()
        .enumerate()
        .map(|(index, folder)| ((folder.account, &folder.server_id), index))
        .collect();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); folders.len()];
    let mut roots = Vec::new();
    for (index, folder) in folders.iter().enumerate() {
        let parent = folder
            .parent
            .as_ref()
            .and_then(|parent| position.get(&(folder.account, parent)))
            .copied()
            .filter(|&parent| parent != index);
        match parent {
            Some(parent) => children[parent].push(index),
            None => roots.push(index),
        }
    }
    let keys: Vec<(u8, String)> = folders
        .iter()
        .map(|folder| (folder.role.rank(), folder.name.sort_key()))
        .collect();
    let sibling_order = |left: &usize, right: &usize| -> Ordering {
        keys[*left]
            .cmp(&keys[*right])
            .then_with(|| folders[*left].server_id.cmp(&folders[*right].server_id))
    };
    for list in &mut children {
        list.sort_by(sibling_order);
    }
    roots.sort_by(sibling_order);

    let mut placed = vec![false; folders.len()];
    let mut rows = Vec::with_capacity(folders.len());
    // Returns how many folders it placed, shown or hidden.
    let mut place = |root: usize, rows: &mut Vec<TreeRow>| -> usize {
        let mut count = 0;
        let mut stack = vec![(root, 0, false)];
        while let Some((index, depth, under_hidden)) = stack.pop() {
            if placed[index] {
                continue;
            }
            placed[index] = true;
            count += 1;
            let hidden = under_hidden || folders[index].hidden;
            if !hidden {
                rows.push(TreeRow {
                    index,
                    depth,
                    has_children: false,
                });
            }
            for &child in children[index].iter().rev() {
                if !placed[child] {
                    stack.push((child, depth + 1, hidden));
                }
            }
        }
        count
    };
    let mut placed_count = 0;
    for &root in &roots {
        placed_count += place(root, &mut rows);
    }
    if placed_count < folders.len() {
        // What is left hangs off a cycle; each pass places the first folder left and what is
        // under it.
        let mut rest: Vec<usize> = (0..folders.len()).collect();
        rest.sort_by(sibling_order);
        for index in rest {
            place(index, &mut rows);
        }
    }
    for at in 0..rows.len() {
        let next_depth = rows.get(at + 1).map(|row| row.depth);
        rows[at].has_children = next_depth == Some(rows[at].depth + 1);
    }
    rows
}

/// Which folder is which, as the user confirmed it where the server doesn't say. It stands over what the server or a guess
/// says of the same folders.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfirmedFolders(Vec<(FolderRole, ServerId)>);

/// What cannot be confirmed about folders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ConfirmFolderError {
    /// Every server says which folder is the inbox, and a folder without a role needs no word.
    #[error("only sent mail, drafts, deleted mail, junk and the archive are for the user to name")]
    Role,
    /// A folder is only one thing, and each thing is one folder.
    #[error("a folder or a role was named twice")]
    Twice,
}

impl ConfirmedFolders {
    /// The roles that can be confirmed.
    pub const ROLES: [FolderRole; 5] = [
        FolderRole::SentItems,
        FolderRole::Drafts,
        FolderRole::DeletedItems,
        FolderRole::JunkEmail,
        FolderRole::Archive,
    ];

    /// What the user confirmed. A role that is not named stays with the server.
    ///
    /// # Errors
    ///
    /// [`ConfirmFolderError`] for another role than one of [`Self::ROLES`], and when a role or a folder is there twice.
    pub fn new(
        folders: impl IntoIterator<Item = (FolderRole, ServerId)>,
    ) -> Result<Self, ConfirmFolderError> {
        let mut all: Vec<(FolderRole, ServerId)> = Vec::new();
        for (role, folder) in folders {
            if !Self::ROLES.contains(&role) {
                return Err(ConfirmFolderError::Role);
            }
            if all.iter().any(|(one, id)| *one == role || *id == folder) {
                return Err(ConfirmFolderError::Twice);
            }
            all.push((role, folder));
        }
        all.sort_unstable_by_key(|(role, _)| *role);
        Ok(Self(all))
    }

    /// The folder confirmed for `role`.
    #[must_use]
    pub fn folder(&self, role: FolderRole) -> Option<&ServerId> {
        self.0
            .iter()
            .find(|(one, _)| *one == role)
            .map(|(_, folder)| folder)
    }

    /// Each of them.
    pub fn iter(&self) -> impl Iterator<Item = (FolderRole, &ServerId)> {
        self.0.iter().map(|(role, folder)| (*role, folder))
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn account(n: u8) -> AccountId {
        AccountId::from_bytes([n; 16]).unwrap()
    }

    fn folder(id: i64, server: &str, parent: Option<&str>, name: &str, role: FolderRole) -> Folder {
        Folder {
            id: FolderId::from_raw(id).unwrap(),
            account: account(1),
            server_id: server.parse().unwrap(),
            parent: parent.map(|parent| parent.parse().unwrap()),
            name: FolderName::new(name),
            role,
            unread: 0,
            total: 0,
            hidden: false,
        }
    }

    fn shown(folders: &[Folder]) -> Vec<String> {
        folder_tree(folders)
            .into_iter()
            .map(|row| {
                format!(
                    "{}{}{}",
                    "  ".repeat(row.depth),
                    folders[row.index].name,
                    if row.has_children { " >" } else { "" }
                )
            })
            .collect()
    }

    #[test]
    fn roles_rank_and_count_as_designed() {
        let mut roles = [
            FolderRole::Regular,
            FolderRole::JunkEmail,
            FolderRole::DeletedItems,
            FolderRole::Archive,
            FolderRole::SentItems,
            FolderRole::Drafts,
            FolderRole::Inbox,
        ];
        roles.sort_by_key(|role| role.rank());
        assert_eq!(
            roles,
            [
                FolderRole::Inbox,
                FolderRole::Drafts,
                FolderRole::SentItems,
                FolderRole::Archive,
                FolderRole::DeletedItems,
                FolderRole::JunkEmail,
                FolderRole::Regular
            ]
        );
        let counts: Vec<CountShown> = roles.iter().map(|role| role.count_shown()).collect();
        assert_eq!(
            counts,
            [
                CountShown::Unread,
                CountShown::Total,
                CountShown::None,
                CountShown::None,
                CountShown::None,
                CountShown::Unread,
                CountShown::Unread
            ]
        );
    }

    #[test]
    fn the_pane_puts_roles_first_then_names_with_subfolders_under_them() {
        let folders = [
            folder(1, "zeta", None, "zeta", FolderRole::Regular),
            folder(2, "junk", None, "Junk Email", FolderRole::JunkEmail),
            folder(3, "alpha", None, "Alpha", FolderRole::Regular),
            folder(4, "inbox", Some("root"), "Inbox", FolderRole::Inbox),
            folder(5, "sub-b", Some("inbox"), "beta", FolderRole::Regular),
            folder(6, "sub-a", Some("inbox"), "Able", FolderRole::Regular),
            folder(7, "deep", Some("sub-a"), "Deep", FolderRole::Regular),
            folder(8, "sent", None, "Sent Items", FolderRole::SentItems),
            folder(9, "archive", None, "Archive", FolderRole::Archive),
            folder(
                10,
                "deleted",
                None,
                "Deleted Items",
                FolderRole::DeletedItems,
            ),
            folder(11, "drafts", None, "Drafts", FolderRole::Drafts),
        ];
        assert_eq!(
            shown(&folders),
            [
                "Inbox >",
                "  Able >",
                "    Deep",
                "  beta",
                "Drafts",
                "Sent Items",
                "Archive",
                "Deleted Items",
                "Junk Email",
                "Alpha",
                "zeta",
            ]
        );
    }

    #[test]
    fn equal_names_are_ordered_by_server_id() {
        let folders = [
            folder(1, "b", None, "Same", FolderRole::Regular),
            folder(2, "a", None, "same", FolderRole::Regular),
        ];
        let order: Vec<usize> = folder_tree(&folders).iter().map(|row| row.index).collect();
        assert_eq!(order, [1, 0]);
    }

    #[test]
    fn parents_are_matched_within_the_account() {
        let mut other = folder(2, "child", Some("parent"), "Child", FolderRole::Regular);
        other.account = account(2);
        let folders = [
            folder(1, "parent", None, "Parent", FolderRole::Regular),
            other,
        ];
        assert_eq!(shown(&folders), ["Child", "Parent"]);
    }

    #[test]
    fn cycles_and_self_parents_still_show_every_folder() {
        let folders = [
            folder(1, "a", Some("b"), "A", FolderRole::Regular),
            folder(2, "b", Some("a"), "B", FolderRole::Regular),
            folder(3, "c", Some("c"), "C", FolderRole::Regular),
            folder(4, "d", Some("a"), "D", FolderRole::Regular),
        ];
        assert_eq!(shown(&folders), ["C", "A >", "  B", "  D"]);
    }

    #[test]
    fn hidden_folders_are_left_out_with_their_subfolders() {
        let mut folders = vec![
            folder(1, "inbox", None, "Inbox", FolderRole::Inbox),
            folder(
                2,
                "hidden",
                None,
                "Conversation History",
                FolderRole::Regular,
            ),
            folder(3, "under", Some("hidden"), "Under", FolderRole::Regular),
            folder(4, "deeper", Some("under"), "Deeper", FolderRole::Regular),
            folder(5, "child", Some("inbox"), "Child", FolderRole::Regular),
        ];
        folders[1].hidden = true;
        assert_eq!(shown(&folders), ["Inbox >", "  Child"]);
        // A hidden folder in a cycle hides the cycle, and only it.
        folders[1].parent = Some("deeper".parse().unwrap());
        assert_eq!(shown(&folders), ["Inbox >", "  Child"]);
        folders[1].hidden = false;
        folders[4].hidden = true;
        let rows = folder_tree(&folders);
        assert_eq!(rows.len(), 4);
        assert!(!rows[0].has_children, "a hidden subfolder gets no chevron");
    }

    #[test]
    fn a_deep_chain_is_walked_without_recursion() {
        let depth = 50_000;
        let folders: Vec<Folder> = (0..depth)
            .map(|level| {
                let parent = (level > 0).then(|| format!("f{}", level - 1));
                folder(
                    level + 1,
                    &format!("f{level}"),
                    parent.as_deref(),
                    "x",
                    FolderRole::Regular,
                )
            })
            .collect();
        let rows = folder_tree(&folders);
        assert_eq!(rows.len(), folders.len());
        assert_eq!(
            rows.last().unwrap().depth,
            usize::try_from(depth - 1).unwrap()
        );
    }

    #[test]
    fn folder_names_are_one_clean_line_and_redacted() {
        let name = FolderName::new("  Private\n\u{202E}stuff ");
        assert_eq!(name.as_str(), "Private stuff");
        assert_eq!(name.to_string(), "Private stuff");
        assert_eq!(name.sort_key(), "private stuff");
        assert_eq!(format!("{name:?}"), "FolderName(<redacted>)");
        let folder = folder(1, "x", None, "Private", FolderRole::Regular);
        assert!(!format!("{folder:?}").contains("Private"));
        assert_eq!(
            FolderName::new(&"n".repeat(MAX_FOLDER_NAME_CHARS + 1))
                .as_str()
                .len(),
            MAX_FOLDER_NAME_CHARS
        );
    }

    proptest! {
        #[test]
        fn any_parent_graph_shows_every_folder_once_under_its_parent(
            parents in proptest::collection::vec(proptest::option::of(0_usize..24), 0..24),
            names in proptest::collection::vec("[a-c]{0,2}", 24),
        ) {
            let folders: Vec<Folder> = parents
                .iter()
                .enumerate()
                .map(|(index, parent)| {
                    let parent = parent.map(|parent| format!("s{parent}"));
                    folder(
                        i64::try_from(index).unwrap() + 1,
                        &format!("s{index}"),
                        parent.as_deref(),
                        &names[index],
                        FolderRole::Regular,
                    )
                })
                .collect();
            let rows = folder_tree(&folders);
            let mut seen: Vec<usize> = rows.iter().map(|row| row.index).collect();
            seen.sort_unstable();
            prop_assert_eq!(seen, (0..folders.len()).collect::<Vec<_>>());
            prop_assert!(rows.first().is_none_or(|row| row.depth == 0));
            for pair in rows.windows(2) {
                prop_assert!(pair[1].depth <= pair[0].depth + 1);
                prop_assert_eq!(pair[0].has_children, pair[1].depth == pair[0].depth + 1);
            }
            // A row deeper than 0 sits under its own parent: the nearest row above it one level up.
            for (at, row) in rows.iter().enumerate() {
                if row.depth > 0 {
                    let above = rows[..at].iter().rev().find(|other| other.depth == row.depth - 1).unwrap();
                    prop_assert_eq!(folders[row.index].parent.as_ref(), Some(&folders[above.index].server_id));
                }
            }
        }
    }

    #[test]
    fn a_folder_is_confirmed_for_one_thing() {
        let id = |text: &str| text.parse::<ServerId>().unwrap();
        let both = [
            (FolderRole::Archive, id("a")),
            (FolderRole::SentItems, id("s")),
        ];
        let confirmed = ConfirmedFolders::new(both.clone()).unwrap();
        assert_eq!(confirmed.folder(FolderRole::SentItems), Some(&id("s")));
        assert_eq!(confirmed.folder(FolderRole::Drafts), None);
        assert_eq!(confirmed.iter().count(), 2);
        // In whichever order they were named.
        let [first, second] = both;
        assert_eq!(ConfirmedFolders::new([second, first]), Ok(confirmed));
        for role in [FolderRole::Inbox, FolderRole::Regular] {
            assert_eq!(
                ConfirmedFolders::new([(role, id("a"))]),
                Err(ConfirmFolderError::Role)
            );
        }
        for twice in [
            [(FolderRole::Archive, "a"), (FolderRole::Archive, "b")],
            [(FolderRole::Archive, "a"), (FolderRole::Drafts, "a")],
        ] {
            assert_eq!(
                ConfirmedFolders::new(twice.map(|(role, text)| (role, id(text)))),
                Err(ConfirmFolderError::Twice)
            );
        }
    }
}
