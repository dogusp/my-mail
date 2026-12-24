//! Where folders are at a server that knows them by their path alone (IMAP). A folder's [`ServerId`] is then a token my-mail made for
//! it, which stays when the folder is renamed; the store keeps both.

use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};

use my_mail_model::ServerId;

/// The paths of an account's folders by their tokens. Every clone is the same table, so what the engine learns, reading and
/// searching know too. A path can name a person or a project: `Debug` shows only how many there are.
#[derive(Clone, Default)]
pub struct FolderPaths(Arc<RwLock<HashMap<ServerId, String>>>);

impl FolderPaths {
    /// Takes over what the store has, in place of everything known before.
    pub fn renew(&self, paths: HashMap<ServerId, String>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = paths;
    }

    /// Adds a folder that was just made, or that only an import knows. The store's word goes before it: one whose place is known stays
    /// where it is.
    pub fn learn(&self, folder: &ServerId, path: &str) {
        let mut paths = self.0.write().unwrap_or_else(PoisonError::into_inner);
        if !paths.contains_key(folder) {
            paths.insert(folder.clone(), path.to_owned());
        }
    }

    /// Where the folder is; `None` when the store has not told yet, or there is no such folder.
    #[must_use]
    pub fn path(&self, folder: &ServerId) -> Option<String> {
        let paths = self.0.read().unwrap_or_else(PoisonError::into_inner);
        paths.get(folder).cloned()
    }

    /// The token of the folder at `path`, compared letter by letter; `None` for a new one, which needs a new token.
    #[must_use]
    pub fn token(&self, path: &str) -> Option<ServerId> {
        let paths = self.0.read().unwrap_or_else(PoisonError::into_inner);
        let mut all = paths.iter();
        all.find(|(_, known)| *known == path)
            .map(|(token, _)| token.clone())
    }
}

impl std::fmt::Debug for FolderPaths {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let paths = self.0.read().unwrap_or_else(PoisonError::into_inner);
        write!(formatter, "FolderPaths({})", paths.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_clone_knows_what_one_learned() {
        let token = |text: &str| text.parse::<ServerId>().unwrap();
        let paths = FolderPaths::default();
        let other = paths.clone();
        assert_eq!(other.path(&token("a")), None);
        paths.renew(HashMap::from([
            (token("a"), "Work/Ann".to_owned()),
            (token("b"), "Sent".to_owned()),
        ]));
        assert_eq!(other.path(&token("a")).as_deref(), Some("Work/Ann"));
        assert_eq!(other.token("Sent"), Some(token("b")));
        assert_eq!(other.token("sent"), None);
        assert!(!format!("{other:?}").contains("Ann"));
        // Renamed: the same token, and the old path is nobody's.
        paths.renew(HashMap::from([(token("a"), "Home/Ann".to_owned())]));
        assert_eq!(other.token("Home/Ann"), Some(token("a")));
        assert_eq!(other.token("Work/Ann"), None);
        assert_eq!(other.path(&token("b")), None);
        // What an import knows is added, and moves nothing.
        paths.learn(&token("c"), "Old");
        paths.learn(&token("a"), "Elsewhere");
        assert_eq!(other.path(&token("c")).as_deref(), Some("Old"));
        assert_eq!(other.path(&token("a")).as_deref(), Some("Home/Ann"));
    }
}
