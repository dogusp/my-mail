//! The folders of a source, put together from the names of files, of folders and of labels.
//!
//! A folder is told only when there is something in it, after the one it is in.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use icu_normalizer::ComposingNormalizerBorrowed;
use my_mail_model::{FolderName, MAX_FOLDER_NAME_CHARS};

use crate::found::{Folder, FolderId, Role};

/// Folders of one source, and in each other.
const MAX_FOLDERS: usize = 100_000;
const MAX_DEPTH: usize = 64;
/// Folders beyond these that are told apart, to be counted.
const MAX_BEYOND: usize = 1_000_000;
/// A folder whose own name leaves nothing to show.
const UNNAMED: &str = "Folder without a name";

/// A folder that may not have been told yet: its place, and for one that was too many, in whose place this is the
/// folder it would be in, what tells it from others of that kind (otherwise 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Node(usize, u64);

/// The source itself.
pub(crate) const TOP: Node = Node(0, 0);

impl Node {
    const fn is_beyond(self) -> bool {
        self.1 != 0
    }
}

struct Own {
    parent: Node,
    depth: usize,
    name: FolderName,
    role: Option<Role>,
    id: Option<FolderId>,
    /// What tells it from the others in the same folder.
    exact: Vec<u8>,
    /// Whether a file has its messages in it.
    has_file: bool,
}

pub(crate) struct Tree {
    nodes: Vec<Own>,
    /// By the folder it is in and its exact name.
    known: HashMap<(Node, Vec<u8>), Node>,
    /// The names that are taken in a folder, as [`folded`], and the last number each got.
    taken: HashMap<(Node, String), u32>,
    told: u32,
    /// The folders that were too many, each once.
    beyond: HashSet<u64>,
}

impl Default for Tree {
    fn default() -> Self {
        Self {
            nodes: vec![Own {
                parent: TOP,
                depth: 0,
                name: FolderName::default(),
                role: None,
                id: None,
                exact: Vec::new(),
                has_file: false,
            }],
            known: HashMap::new(),
            taken: HashMap::new(),
            told: 0,
            beyond: HashSet::new(),
        }
    }
}

impl Tree {
    /// The folder with this name in `parent`, the same one every time. `exact` is what tells it from others, `name`
    /// what is shown. Beyond the most there can be, its messages are in `parent`.
    pub(crate) fn node(
        &mut self,
        parent: Node,
        exact: &[u8],
        name: &str,
        role: Option<Role>,
    ) -> Node {
        let key = (parent, exact.to_vec());
        if let Some(node) = self.known.get(&key) {
            return *node;
        }
        let depth = self.nodes[parent.0].depth + 1;
        if self.nodes.len() > MAX_FOLDERS || depth > MAX_DEPTH || parent.is_beyond() {
            let mut hasher = DefaultHasher::new();
            key.hash(&mut hasher);
            let own = hasher.finish().max(1);
            if self.beyond.len() < MAX_BEYOND {
                self.beyond.insert(own);
            }
            return Node(parent.0, own);
        }
        let node = Node(self.nodes.len(), 0);
        self.nodes.push(Own {
            parent,
            depth,
            name: FolderName::new(name),
            role,
            id: None,
            exact: exact.to_vec(),
            has_file: false,
        });
        self.known.insert(key, node);
        node
    }

    /// The folder this one is in; `None` for the source itself.
    pub(crate) fn parent(&self, node: Node) -> Option<Node> {
        (node != TOP).then(|| match node {
            // One that was too many is that one already.
            Node(own, 1..) => Node(own, 0),
            Node(own, 0) => self.nodes[own].parent,
        })
    }

    /// How many folders were too many.
    pub(crate) fn too_many(&self) -> u64 {
        self.beyond.len() as u64
    }

    /// What a folder in this one is used for if it does not say so itself: what is in the bin was deleted, however it is
    /// sorted there.
    pub(crate) fn passed_on(&self, node: Node) -> Option<Role> {
        self.nodes[node.0]
            .role
            .filter(|role| matches!(role, Role::Deleted | Role::Junk))
    }

    /// The folder for a file of messages. When another file has it already (`Work` beside `Work.mbox`), it is one
    /// more with the same name.
    pub(crate) fn node_of_file(
        &mut self,
        parent: Node,
        exact: &[u8],
        name: &str,
        role: Option<Role>,
    ) -> Node {
        let mut exact = exact.to_vec();
        loop {
            let node = self.node(parent, &exact, name, role);
            if node.is_beyond() {
                return node;
            }
            let own = &mut self.nodes[node.0];
            if !own.has_file {
                own.has_file = true;
                return node;
            }
            // No name of a file has this byte.
            exact.push(0);
        }
    }

    /// The folder `node` for a file of messages in it, as [`node_of_file`](Self::node_of_file) does it.
    pub(crate) fn with_file(&mut self, node: Node) -> Node {
        if node.is_beyond() {
            return node;
        }
        let own = &mut self.nodes[node.0];
        if node == TOP || !own.has_file {
            own.has_file = true;
            return node;
        }
        let (parent, exact) = (own.parent, own.exact.clone());
        let (name, role) = (own.name.clone(), own.role);
        self.node_of_file(parent, &exact, name.as_str(), role)
    }

    /// The number of a folder. It, and those it is in, are told to `tell` if they were not yet.
    pub(crate) fn tell(&mut self, node: Node, tell: &mut dyn FnMut(Folder)) -> FolderId {
        // From the one that is known down to this one.
        let mut path = Vec::new();
        // One that was too many is the one it would be in.
        let mut at = Node(node.0, 0);
        let mut parent = loop {
            if let Some(id) = self.nodes[at.0].id {
                break Some(id);
            }
            path.push(at);
            if at == TOP {
                break None;
            }
            at = self.nodes[at.0].parent;
            if at == TOP {
                break None;
            }
        };
        if parent == Some(FolderId::TOP) {
            parent = None;
        }
        let mut last = parent.unwrap_or(FolderId::TOP);
        for node in path.into_iter().rev() {
            let id = if node == TOP {
                FolderId::TOP
            } else {
                self.told += 1;
                FolderId(self.told)
            };
            let name = self.distinct(node);
            let own = &mut self.nodes[node.0];
            own.id = Some(id);
            tell(Folder {
                id,
                parent,
                name,
                role: own.role,
            });
            parent = Some(id);
            last = id;
        }
        last
    }

    /// The name of a folder, with a number if one beside it looks the same.
    fn distinct(&mut self, node: Node) -> FolderName {
        if node == TOP {
            return FolderName::default();
        }
        let own = &self.nodes[node.0];
        let parent = own.parent;
        let name = match own.name.as_str() {
            "" => UNNAMED,
            name => name,
        };
        let mut number = self
            .taken
            .get(&(parent, folded(name)))
            .copied()
            .unwrap_or(0);
        loop {
            number += 1;
            let shown = if number == 1 {
                name.to_owned()
            } else {
                let end = format!(" ({number})");
                let room = MAX_FOLDER_NAME_CHARS - end.len();
                name.chars().take(room).chain(end.chars()).collect()
            };
            let key = (parent, folded(&shown));
            // It can be the name of another: `Work (2)`.
            if number == 1 || !self.taken.contains_key(&key) {
                self.taken.insert((parent, folded(name)), number);
                self.taken.entry(key).or_insert(1);
                return FolderName::new(&shown);
            }
        }
    }
}

/// What makes two names look the same: case, and letters written as one character or as two.
fn folded(name: &str) -> String {
    ComposingNormalizerBorrowed::new_nfc()
        .normalize(&name.to_lowercase())
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(tree: &mut Tree, node: Node) -> (FolderId, Vec<(u32, Option<u32>, String)>) {
        let mut all = Vec::new();
        let id = tree.tell(node, &mut |folder: Folder| {
            let parent = folder.parent.map(|parent| parent.0);
            all.push((folder.id.0, parent, folder.name.to_string()));
        });
        (id, all)
    }

    fn add(tree: &mut Tree, parent: Node, name: &str) -> Node {
        tree.node(parent, name.as_bytes(), name, None)
    }

    #[test]
    fn a_folder_is_told_once_and_after_the_one_it_is_in() {
        let mut tree = Tree::default();
        let work = add(&mut tree, TOP, "Work");
        let rome = add(&mut tree, work, "Rome");
        let empty = add(&mut tree, work, "Empty");
        assert_ne!(rome, empty);
        let (id, all) = told(&mut tree, rome);
        assert_eq!(id, FolderId(2));
        assert_eq!(all, [(1, None, "Work".into()), (2, Some(1), "Rome".into())]);
        assert_eq!(told(&mut tree, rome), (FolderId(2), Vec::new()));
        assert_eq!(told(&mut tree, work), (FolderId(1), Vec::new()));
        assert_eq!(add(&mut tree, work, "Rome"), rome);
        // What lies in the source itself.
        assert_eq!(
            told(&mut tree, TOP),
            (FolderId::TOP, vec![(0, None, String::new())])
        );
        let other = add(&mut tree, TOP, "Other");
        assert_eq!(told(&mut tree, other).1, [(3, None, "Other".into())]);
    }

    #[test]
    fn names_that_look_the_same_get_a_number() {
        let mut tree = Tree::default();
        let mut names = Vec::new();
        for name in [
            "Work",
            "WORK",
            "work (2)",
            "work",
            "Bu\u{308}ro",
            "BÜRO",
            "",
            "\u{200b}",
        ] {
            let node = add(&mut tree, TOP, name);
            names.extend(told(&mut tree, node).1.into_iter().map(|(_, _, name)| name));
        }
        assert_eq!(
            names,
            [
                "Work",
                "WORK (2)",
                "work (2) (2)",
                "work (3)",
                "Bu\u{308}ro",
                "BÜRO (2)",
                "Folder without a name",
                "Folder without a name (2)",
            ]
        );
        // In another folder it is free.
        let inner = add(&mut tree, TOP, "Inner");
        let node = add(&mut tree, inner, "work");
        assert_eq!(told(&mut tree, node).1[1].2, "work");
        // The number has room at the end of the longest name.
        let long = "é".repeat(255);
        for _ in 0..2 {
            let node = tree.node_of_file(TOP, b"long", &long, None);
            let name = told(&mut tree, node).1.remove(0).2;
            assert_eq!(name.chars().count(), 255);
        }
    }

    #[test]
    fn two_files_are_never_one_folder() {
        let mut tree = Tree::default();
        let first = tree.node_of_file(TOP, b"Work", "Work", None);
        let second = tree.node_of_file(TOP, b"Work", "Work", None);
        let third = tree.node_of_file(TOP, b"Work", "Work", None);
        assert!(first != second && second != third && first != third);
        assert_eq!(tree.with_file(TOP), TOP);
        assert_eq!(tree.with_file(TOP), TOP);
        let rome = add(&mut tree, first, "Rome");
        assert_eq!(tree.with_file(rome), rome);
        let more = tree.with_file(rome);
        assert_ne!(more, rome);
        assert_eq!(told(&mut tree, more).1[1].2, "Rome");
        // The folder beside the file is the one of the first.
        assert_eq!(add(&mut tree, TOP, "Work"), first);
    }

    #[test]
    fn the_folder_of_a_second_file_is_no_other_folder() {
        let mut tree = Tree::default();
        tree.node_of_file(TOP, b"Work", "Work", None);
        let second = tree.node_of_file(TOP, b"Work", "Work", None);
        assert_ne!(tree.node(TOP, b"Work\x01", "Work\x01", None), second);
    }

    #[test]
    fn only_deleted_and_junk_are_passed_on() {
        let mut tree = Tree::default();
        for (name, role, expected) in [
            ("a", Some(Role::Deleted), Some(Role::Deleted)),
            ("b", Some(Role::Junk), Some(Role::Junk)),
            ("c", Some(Role::Sent), None),
            ("d", None, None),
        ] {
            let node = tree.node(TOP, name.as_bytes(), name, role);
            assert_eq!(tree.passed_on(node), expected);
        }
    }

    #[test]
    fn too_many_folders_become_the_one_they_are_in() {
        let mut tree = Tree::default();
        let mut node = TOP;
        for _ in 0..64 {
            node = add(&mut tree, node, "a");
        }
        assert_eq!(tree.too_many(), 0);
        let (deepest, _) = told(&mut tree, node);
        for _ in 0..3 {
            // Two in each other and one beside them, however often they are asked for.
            let beyond = add(&mut tree, node, "a");
            assert_eq!(told(&mut tree, beyond), (deepest, Vec::new()));
            let further = add(&mut tree, beyond, "a");
            assert_eq!(told(&mut tree, further).0, deepest);
            let file = tree.node_of_file(node, b"b", "b", None);
            assert_eq!(told(&mut tree, file).0, deepest);
            assert_eq!(tree.with_file(file), file);
            assert_eq!(tree.too_many(), 3);
        }
        let mut tree = Tree::default();
        for index in 0..100_000 {
            assert_ne!(add(&mut tree, TOP, &index.to_string()), TOP);
        }
        let more = add(&mut tree, TOP, "one more");
        assert_eq!(told(&mut tree, more).0, FolderId::TOP);
        assert_eq!(tree.too_many(), 1);
    }

    #[test]
    fn many_equal_names_take_no_longer_and_longer() {
        let mut tree = Tree::default();
        let mut last = String::new();
        for index in 0..50_000_u32 {
            let node = tree.node(TOP, &index.to_le_bytes(), "Inbox", None);
            last = told(&mut tree, node).1.remove(0).2;
        }
        assert_eq!(last, "Inbox (50000)");
    }
}
