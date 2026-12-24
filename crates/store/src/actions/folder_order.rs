//! Which changes to folders need another one first.
//!
//! Changes go past one that comes to nothing (`pace.rs`), but the server would refuse some of them then: a name that only becomes free once an
//! earlier change is done, or a move into a folder that still lies inside the one that is moved. Those wait for the other one.

use std::collections::{BTreeMap, BTreeSet};

use crate::StoreError;
use crate::db::Db;

/// How deep folders are followed.
const MAX_DEPTH: usize = 100;

/// A folder as the user has it, and what of it the server does not have yet.
struct Folder {
    id: i64,
    server_id: String,
    name: String,
    parent: Option<String>,
    change: Option<Change>,
}

struct Change {
    step: i64,
    is_created: bool,
    is_moved: bool,
    is_renamed: bool,
    server_name: String,
    server_parent: Option<String>,
}

impl Folder {
    /// The parent the server has it in.
    fn server_parent(&self) -> Option<&str> {
        match &self.change {
            Some(change) => change.server_parent.as_deref(),
            None => self.parent.as_deref(),
        }
    }

    /// The name and the parent its change asks for next. A new one is made as it was first asked for.
    fn wanted(&self, change: &Change) -> (String, Option<String>) {
        let (name, parent) = if change.is_created {
            (&change.server_name, &change.server_parent)
        } else {
            (&self.name, &self.parent)
        };
        (name.to_lowercase(), parent.clone())
    }
}

/// The folders of `account` whose change needs that of another one first.
pub(super) fn waiting(db: Db<'_>, account: &str) -> Result<Vec<i64>, StoreError> {
    let changes = db.count(
        "SELECT count(*) FROM folder_changes AS c JOIN folders AS f ON f.id = c.folder_id WHERE f.account_id = ?1",
        [account],
    )?;
    if changes < 2 {
        return Ok(Vec::new());
    }
    let folders = db.all(
        "SELECT f.id, f.server_id, f.name, f.parent_server_id, c.step_id, c.created, c.moved, c.renamed, c.server_name, c.server_parent \
         FROM folders AS f LEFT JOIN folder_changes AS c ON c.folder_id = f.id WHERE f.account_id = ?1",
        [account],
        |row| {
            let change = match row.get::<_, Option<i64>>(4)? {
                Some(step) => Some(Change {
                    step,
                    is_created: row.get(5)?,
                    is_moved: row.get(6)?,
                    is_renamed: row.get(7)?,
                    server_name: row.get(8)?,
                    server_parent: row.get(9)?,
                }),
                None => None,
            };
            Ok(Folder {
                id: row.get(0)?,
                server_id: row.get(1)?,
                name: row.get(2)?,
                parent: row.get(3)?,
                change,
            })
        },
    )?;
    Ok(among(&folders))
}

fn among(folders: &[Folder]) -> Vec<i64> {
    let by_server_id: BTreeMap<&str, &Folder> = folders
        .iter()
        .map(|folder| (folder.server_id.as_str(), folder))
        .collect();
    let changed: Vec<(&Folder, &Change)> = folders
        .iter()
        .filter_map(|folder| Some((folder, folder.change.as_ref()?)))
        .collect();
    let mut needs: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
    for (folder, change) in &changed {
        let needed = needs.entry(folder.id).or_default();
        // The name is another one's still, and the user gave that another name or place before.
        if change.is_created || change.is_moved || change.is_renamed {
            let (name, parent) = folder.wanted(change);
            needed.extend(
                changed
                    .iter()
                    .filter(|(other, theirs)| {
                        !theirs.is_created
                            && (theirs.is_moved || theirs.is_renamed)
                            && (theirs.step, other.id) < (change.step, folder.id)
                            && theirs.server_parent == parent
                            && theirs.server_name.to_lowercase() == name
                    })
                    .map(|(other, _)| other.id),
            );
        }
        // At the server the new parent lies in the folder itself, until what is between them is moved out.
        if change.is_moved && !change.is_created {
            let mut between = Vec::new();
            let mut at = folder.parent.as_deref();
            for _ in 0..MAX_DEPTH {
                let Some(next) = at.and_then(|id| by_server_id.get(id)) else {
                    break;
                };
                if next.id == folder.id {
                    needed.append(&mut between.into_iter().collect());
                    break;
                }
                if next.change.as_ref().is_some_and(|change| change.is_moved) {
                    between.push(next.id);
                }
                at = next.server_parent();
            }
        }
    }
    // Two that need each other would wait for ever: they are sent, and the server says what it does not take.
    needs
        .keys()
        .copied()
        .filter(|id| !needs[id].is_empty() && !reaches(&needs, *id))
        .collect()
}

/// Whether `id` needs itself, over however many others.
fn reaches(needs: &BTreeMap<i64, BTreeSet<i64>>, id: i64) -> bool {
    let (mut seen, mut open) = (BTreeSet::new(), vec![id]);
    while let Some(one) = open.pop() {
        for next in needs.get(&one).into_iter().flatten() {
            if *next == id {
                return true;
            }
            if seen.insert(*next) {
                open.push(*next);
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder `name` in `parent`, which is `server` at the server, changed in `step`.
    fn moved(id: i64, now: (&str, &str), server: (&str, &str), step: i64) -> Folder {
        Folder {
            id,
            server_id: format!("f{id}"),
            name: now.0.to_owned(),
            parent: Some(now.1.to_owned()),
            change: Some(Change {
                step,
                is_created: false,
                is_moved: now.1 != server.1,
                is_renamed: now.0 != server.0,
                server_name: server.0.to_owned(),
                server_parent: Some(server.1.to_owned()),
            }),
        }
    }

    #[test]
    fn a_name_is_waited_for_until_it_is_free() {
        let first = moved(1, ("Old", "top"), ("Work", "top"), 1);
        let second = moved(2, ("WORK", "top"), ("New", "top"), 2);
        assert_eq!(among(&[first, second]), [2]);
        // Elsewhere the same name is another one's.
        let first = moved(1, ("Old", "top"), ("Work", "top"), 1);
        let second = moved(2, ("Work", "f9"), ("New", "f9"), 2);
        assert_eq!(among(&[first, second]), [0_i64; 0]);
    }

    #[test]
    fn a_new_folder_waits_for_its_name() {
        let first = moved(1, ("Work", "bin"), ("Work", "top"), 1);
        let mut second = moved(2, ("Work", "top"), ("Work", "top"), 2);
        second.change.as_mut().unwrap().is_created = true;
        assert_eq!(among(&[first, second]), [2]);
    }

    #[test]
    fn a_folder_is_not_moved_into_what_still_lies_in_it() {
        // At the server 2 lies in 1, and 3 in 2. The user took 2 out and put 1 into 3.
        let outer = moved(1, ("A", "f3"), ("A", "top"), 2);
        let middle = moved(2, ("B", "top"), ("B", "f1"), 1);
        let inner = Folder {
            id: 3,
            server_id: "f3".to_owned(),
            name: "C".to_owned(),
            parent: Some("f2".to_owned()),
            change: None,
        };
        assert_eq!(among(&[outer, middle, inner]), [1]);
    }

    #[test]
    fn two_that_need_each_other_do_not_wait() {
        // At the server 1 lies in 2. The user put 2 into it, and it is to have the name and the place 2 had.
        let first = moved(1, ("Work", "top"), ("Inner", "f2"), 3);
        let second = moved(2, ("Old", "f1"), ("Work", "top"), 1);
        let needs = among(&[first, second]);
        assert!(needs.is_empty(), "{needs:?}");
    }
}
