//! Where contacts are: the main folder ("Contacts") and the folders the user made.
//!
//! <https://learn.microsoft.com/graph/api/user-list-contactfolders>, `contactfolder-list-childfolders` (read
//! 2026-12-23). my-mail reads them and makes none: its screens have groups, not folders.

use std::collections::{HashSet, VecDeque};
use std::fmt;

use serde_json::Value;
use url::Url;

use crate::client::{Call, GraphClient, IMMUTABLE_IDS, unexpected};
use crate::error::GraphError;
use crate::folders::MAX_ID_LEN;
use crate::text;
use crate::tokens::AccessTokens;

/// The most folders read. People have a handful.
const MAX_FOLDERS: usize = 500;
/// The longest name kept, in characters.
const MAX_NAME_CHARS: usize = 255;

/// A contact folder's id: opaque, and constant.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContactFolderId(String);

impl ContactFolderId {
    /// An id stored earlier with [`Self::as_str`]. `None` unless it is a non-empty id of visible ASCII
    /// characters.
    #[must_use]
    pub fn from_stored(id: &str) -> Option<Self> {
        text::identifier(id, MAX_ID_LEN).map(Self)
    }

    /// The id as text, to store it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A folder of contacts beside the main one. `Debug` does not show its name.
#[derive(Clone, PartialEq, Eq)]
pub struct ContactFolder {
    /// Its id.
    pub id: ContactFolderId,
    /// Its name.
    pub name: String,
    /// The folder it is in.
    pub parent: Option<ContactFolderId>,
}

impl fmt::Debug for ContactFolder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContactFolder")
            .field("id", &self.id)
            .field("parent", &self.parent)
            .finish_non_exhaustive()
    }
}

/// In which folder.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ContactPlace {
    /// The main one, where new contacts go in Outlook.
    Main,
    /// Another one.
    Folder(ContactFolderId),
}

impl<T: AccessTokens> GraphClient<T> {
    /// The address of the contacts of a folder, or of something in them.
    pub(super) fn contacts_url(&self, place: &ContactPlace, rest: &[&str]) -> Url {
        let rest = rest.iter().copied();
        match place {
            ContactPlace::Main => self.me(["contacts"].into_iter().chain(rest)),
            ContactPlace::Folder(id) => self.me(["contactFolders", id.as_str(), "contacts"]
                .into_iter()
                .chain(rest)),
        }
    }

    /// The id of the main folder, which following its changes needs; `None` as long as it is empty.
    ///
    /// Microsoft gives the main folder no name of its own to ask by. What is known is that `/me/contacts` is what is in
    /// it, and that a contact names its folder.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn main_contact_folder(&self) -> Result<Option<ContactFolderId>, GraphError> {
        let mut url = self.contacts_url(&ContactPlace::Main, &[]);
        url.query_pairs_mut()
            .append_pair("$select", "parentFolderId")
            .append_pair("$top", "1");
        let ask = |url| Call::get(url).prefer(IMMUTABLE_IDS);
        let (contacts, _) = self.first_items(url, 1, ask).await?;
        let Some(contact) = contacts.first() else {
            return Ok(None);
        };
        contact["parentFolderId"]
            .as_str()
            .and_then(ContactFolderId::from_stored)
            .map(Some)
            .ok_or_else(|| unexpected(200, "a contact in the answer names no folder"))
    }

    /// Every folder of contacts, folders in folders too, parents first. The main one may be among them; the id
    /// says so ([`GraphClient::main_contact_folder`]).
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn contact_folders(&self) -> Result<Vec<ContactFolder>, GraphError> {
        let mut folders: Vec<ContactFolder> = Vec::new();
        let mut known = HashSet::new();
        let mut wanted = VecDeque::from([self.me(["contactFolders"])]);
        while let Some(mut url) = wanted.pop_front() {
            url.query_pairs_mut()
                .append_pair("$select", "displayName,parentFolderId")
                .append_pair("$top", "100");
            let found = match self.whole_list(url, &[], MAX_FOLDERS, parse_folder).await {
                Ok(found) => found,
                // Deleted since its parent was read.
                Err(error) if error.is_missing_item() && !known.is_empty() => continue,
                Err(error) => return Err(error),
            };
            for folder in found {
                if !known.insert(folder.id.clone()) {
                    continue;
                }
                if known.len() > MAX_FOLDERS {
                    return Err(GraphError::EndlessRound);
                }
                wanted.push_back(self.me(["contactFolders", folder.id.as_str(), "childFolders"]));
                folders.push(folder);
            }
        }
        Ok(folders)
    }
}

fn parse_folder(folder: &Value) -> Result<ContactFolder, &'static str> {
    let id = |name: &str| folder[name].as_str().and_then(ContactFolderId::from_stored);
    Ok(ContactFolder {
        id: id("id").ok_or("a contact folder in the answer has no usable id")?,
        name: text::one_line(
            folder["displayName"].as_str().unwrap_or_default(),
            MAX_NAME_CHARS,
        ),
        parent: id("parentFolderId"),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_folder_is_read_and_its_name_not_logged() {
        let folder = parse_folder(
            &json!({"id": "f1", "displayName": "Friends\u{202e}", "parentFolderId": "f0"}),
        );
        let folder = folder.unwrap();
        assert_eq!(folder.name, "Friends");
        assert_eq!(folder.parent, ContactFolderId::from_stored("f0"));
        assert!(!format!("{folder:?}").contains("Friends"));
        assert_eq!(parse_folder(&json!({"id": "f1"})).unwrap().parent, None);
        assert!(parse_folder(&json!({"id": "f 1"})).is_err());
        assert!(parse_folder(&json!(7)).is_err());
    }
}
