//! What a user does to the mailbox around the messages: folders, the list of categories, and
//! which senders go to Focused or Other.
//!
//! Pages read 2026-12-22 (Microsoft's reference): `user-post-mailfolders`,
//! `mailfolder-post-childfolders`, `mailfolder-update`, `mailfolder-move`,
//! `mailfolder-permanentdelete`, `outlookuser-list-mastercategories`,
//! `outlookuser-post-mastercategories`, `outlookcategory-update`, `outlookcategory-delete`,
//! `inferenceclassification-post-overrides`, `-list-overrides` and
//! `inferenceclassificationoverride-delete`.
//!
//! **Doing it twice.** Creating a folder or a category, and moving a folder, are not repeated when
//! their answer is lost: the second time Graph refuses what the first time did ("already exists"),
//! and that refusal would be a lie. The caller gets [`GraphError::OutcomeUnknown`] and looks: the
//! next folder round or category list has it or not.

use std::sync::Arc;

use std::fmt;

use serde_json::{Value, json};
use url::Url;

use crate::actions::{Destination, check_category, inference_name};
use crate::client::{Call, GraphClient, Repeat, unexpected};
use crate::error::GraphError;
use crate::folders::{self, FolderChange, FolderId, FolderRecord, MAX_ID_LEN, WellKnownFolder};
use crate::messages::{self, Inference, Mailbox};
use crate::text;
use crate::tokens::AccessTokens;

/// The longest folder name sent, in characters (Exchange's limit is 255).
const MAX_FOLDER_NAME_CHARS: usize = 255;
/// The most categories read. Outlook has 25 colours for them; people have a few dozen.
const MAX_CATEGORIES: usize = 5_000;
/// The most senders with a Focused or Other instruction ("the maximum number of overrides
/// supported for a mailbox is 1000").
const MAX_OVERRIDES: usize = 1_000;
/// How many names are tried for a deleted folder when Deleted Items has one like it.
const NAMES_TRIED: u32 = 20;

/// A category's colour: one of Outlook's 25, or none (`categoryColor`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CategoryColor(Option<u8>);

impl CategoryColor {
    /// No colour.
    pub const NONE: Self = Self(None);
    /// How many colours there are.
    pub const COUNT: u8 = 25;

    /// The colour `preset{number}`, 0 (red) to 24 (dark cranberry).
    #[must_use]
    pub fn preset(number: u8) -> Option<Self> {
        (number < Self::COUNT).then_some(Self(Some(number)))
    }

    /// Its number; `None` for no colour.
    #[must_use]
    pub fn number(self) -> Option<u8> {
        self.0
    }

    fn graph_name(self) -> String {
        match self.0 {
            Some(number) => format!("preset{number}"),
            None => "none".to_owned(),
        }
    }

    /// Reads `None`, `none`, `preset7`, `Preset7`. A colour this version does not know is none.
    fn parse(name: &str) -> Self {
        name.to_ascii_lowercase()
            .strip_prefix("preset")
            .and_then(|number| number.parse().ok())
            .and_then(Self::preset)
            .unwrap_or(Self::NONE)
    }
}

/// The id of a category in the mailbox's list. Messages know their categories by name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CategoryId(String);

impl CategoryId {
    /// An id kept earlier.
    #[must_use]
    pub fn from_stored(id: &str) -> Option<Self> {
        text::identifier(id, MAX_ID_LEN).map(Self)
    }

    /// The id as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A category of the mailbox's list. `Debug` does not show its name.
#[derive(Clone, PartialEq, Eq)]
pub struct Category {
    /// Its id.
    pub id: CategoryId,
    /// Its name, which messages carry. It cannot be changed.
    pub name: String,
    /// Its colour.
    pub color: CategoryColor,
}

impl fmt::Debug for Category {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Category")
            .field("id", &self.id)
            .field("color", &self.color)
            .finish_non_exhaustive()
    }
}

/// The id of an instruction for a sender.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SenderInferenceId(String);

impl SenderInferenceId {
    /// An id kept earlier.
    #[must_use]
    pub fn from_stored(id: &str) -> Option<Self> {
        text::identifier(id, MAX_ID_LEN).map(Self)
    }

    /// The id as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Where a sender's mail always goes (`inferenceClassificationOverride`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SenderInference {
    /// Its id.
    pub id: SenderInferenceId,
    /// The sender.
    pub sender: Mailbox,
    /// Focused or Other.
    pub inference: Inference,
}

impl<T: AccessTokens> GraphClient<T> {
    /// Creates a folder under `parent`, or at the top of the tree.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]: [`GraphError::AlreadyExists`] when the parent has one of that name,
    /// [`GraphError::OutcomeUnknown`] when the answer was lost.
    pub async fn create_folder(
        &self,
        parent: Option<&FolderId>,
        name: &str,
    ) -> Result<FolderRecord, GraphError> {
        let name = folder_name(name)?;
        let url = match parent {
            Some(parent) => self.me(["mailFolders", parent.as_str(), "childFolders"]),
            None => self.me(["mailFolders"]),
        };
        let call = Call::post(url, Repeat::Never).json(&json!({ "displayName": name }));
        self.folder_answer(&call).await
    }

    /// Gives a folder another name.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; [`GraphError::AlreadyExists`] when there is one of that name beside it.
    pub async fn rename_folder(
        &self,
        folder: &FolderId,
        name: &str,
    ) -> Result<FolderRecord, GraphError> {
        let call = Call::patch(self.me(["mailFolders", folder.as_str()]))
            .json(&json!({ "displayName": folder_name(name)? }));
        self.folder_answer(&call).await
    }

    /// Moves a folder, with everything in it, under another one
    /// ([`WellKnownFolder::Root`] is the top of the tree). It keeps its id.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]: [`GraphError::AlreadyExists`] when the destination has one of that
    /// name, [`GraphError::OutcomeUnknown`] when the answer was lost.
    pub async fn move_folder(
        &self,
        folder: &FolderId,
        to: &Destination,
    ) -> Result<FolderRecord, GraphError> {
        let call = Call::post(
            self.me(["mailFolders", folder.as_str(), "move"]),
            Repeat::Never,
        )
        .json(&json!({ "destinationId": to.as_str() }));
        self.folder_answer(&call).await
    }

    /// Deletes a folder with everything in it: moves it under Deleted Items, from where it can be
    /// moved back.
    ///
    /// Deleted Items may hold a folder of that name already (the user deleted another "2025"
    /// before); then this one goes in as "2025 (2)", as Outlook does. When it cannot be deleted
    /// after all, it gets its own name back.
    ///
    /// # Errors
    ///
    /// As [`GraphClient::move_folder`].
    pub async fn delete_folder(&self, folder: &FolderId) -> Result<FolderRecord, GraphError> {
        let bin = Destination::WellKnown(WellKnownFolder::DeletedItems);
        let taken = match self.move_folder(folder, &bin).await {
            Err(error @ GraphError::AlreadyExists(_)) => error,
            answer => return answer,
        };
        let Some(known) = self.fetch_folder(folder).await? else {
            return Err(taken);
        };
        for number in 2..=NAMES_TRIED {
            let suffix = format!(" ({number})");
            let room = MAX_FOLDER_NAME_CHARS - suffix.len();
            let mut name: String = known.display_name.chars().take(room).collect();
            name.push_str(&suffix);
            match self.rename_folder(folder, &name).await {
                // A sibling has that name.
                Err(GraphError::AlreadyExists(_)) => continue,
                // It may have the name all the same, or still the one tried before.
                Err(error) => return Err(self.kept(&known, error).await),
                Ok(_) => {}
            }
            let error = match self.move_folder(folder, &bin).await {
                Err(GraphError::AlreadyExists(_)) => continue,
                Err(GraphError::OutcomeUnknown(cause)) => match self.fetch_folder(folder).await {
                    Ok(Some(now)) if known.parent_id.is_some() && now.parent_id.is_some() => {
                        if now.parent_id != known.parent_id {
                            return Ok(now);
                        }
                        Arc::try_unwrap(cause).unwrap_or_else(GraphError::OutcomeUnknown)
                    }
                    // Nobody can say where it is, so its name is left alone too.
                    _ => return Err(GraphError::OutcomeUnknown(cause)),
                },
                Err(error) => error,
                moved => return moved,
            };
            return Err(self.kept(&known, error).await);
        }
        Err(self.kept(&known, taken).await)
    }

    /// Gives a folder that was not deleted, because of `error`, its own name back.
    async fn kept(&self, known: &FolderRecord, error: GraphError) -> GraphError {
        if let Err(problem) = self.rename_folder(&known.id, &known.display_name).await {
            // Why it was not deleted says more, and is the same trouble more often than not.
            tracing::warn!(error = %problem, "a folder could not be given its name back");
        }
        error
    }

    /// Deletes a folder and everything in it for good. One that is gone already is no error.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found".
    pub async fn delete_folder_forever(&self, folder: &FolderId) -> Result<(), GraphError> {
        self.gone(&Call::post(
            self.me(["mailFolders", folder.as_str(), "permanentDelete"]),
            Repeat::Harmless,
        ))
        .await
    }

    /// The mailbox's categories, with their colours.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn categories(&self) -> Result<Vec<Category>, GraphError> {
        self.whole_list(self.categories_url(), &[], MAX_CATEGORIES, parse_category)
            .await
    }

    /// Adds a category to the mailbox's list.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; Graph refuses a name the list already has, and
    /// [`GraphError::OutcomeUnknown`] means the answer was lost.
    pub async fn create_category(
        &self,
        name: &str,
        color: CategoryColor,
    ) -> Result<Category, GraphError> {
        check_category(name)?;
        let call = Call::post(self.categories_url(), Repeat::Never)
            .json(&json!({ "displayName": name.trim(), "color": color.graph_name() }));
        self.category_answer(&call).await
    }

    /// Gives a category another colour (its name cannot be changed).
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn recolor_category(
        &self,
        id: &CategoryId,
        color: CategoryColor,
    ) -> Result<Category, GraphError> {
        let call = Call::patch(self.me(["outlook", "masterCategories", id.as_str()]))
            .json(&json!({ "color": color.graph_name() }));
        self.category_answer(&call).await
    }

    /// Takes a category off the mailbox's list. Messages keep its name, without a colour. One
    /// that is gone already is no error.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found".
    pub async fn delete_category(&self, id: &CategoryId) -> Result<(), GraphError> {
        self.gone(&Call::delete(self.me([
            "outlook",
            "masterCategories",
            id.as_str(),
        ])))
        .await
    }

    /// The senders whose mail always goes to Focused or to Other.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn sender_inferences(&self) -> Result<Vec<SenderInference>, GraphError> {
        self.whole_list(self.overrides_url(), &[], MAX_OVERRIDES, parse_override)
            .await
    }

    /// Always puts mail from `sender` under Focused or Other from now on; an instruction the
    /// mailbox already has for that address is changed. Mail that is already there stays where it
    /// is ([`MessageAction::SetInference`](crate::MessageAction::SetInference) moves one).
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn set_sender_inference(
        &self,
        sender: &Mailbox,
        inference: Inference,
    ) -> Result<SenderInference, GraphError> {
        // "If an override already exists with the same SMTP address, then [its] fields are
        // updated": twice is once.
        let call = Call::post(self.overrides_url(), Repeat::Harmless).json(&json!({
            "classifyAs": inference_name(inference),
            "senderEmailAddress": email_address(sender)?,
        }));
        self.answer(&call, parse_override).await
    }

    /// Leaves mail from a sender to Outlook again. An instruction that is gone already is no error.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found".
    pub async fn forget_sender_inference(&self, id: &SenderInferenceId) -> Result<(), GraphError> {
        self.gone(&Call::delete(self.me([
            "inferenceClassification",
            "overrides",
            id.as_str(),
        ])))
        .await
    }

    fn categories_url(&self) -> Url {
        self.me(["outlook", "masterCategories"])
    }

    fn overrides_url(&self) -> Url {
        self.me(["inferenceClassification", "overrides"])
    }

    async fn folder_answer(&self, call: &Call) -> Result<FolderRecord, GraphError> {
        self.answer(call, |folder| match folders::parse_folder(folder)? {
            FolderChange::Upsert(record) => Ok(record),
            FolderChange::Removed { .. } => Err("the folder in the answer is a removed one"),
        })
        .await
    }

    async fn category_answer(&self, call: &Call) -> Result<Category, GraphError> {
        self.answer(call, parse_category).await
    }

    /// Sends a request and reads what it answers with. An answer that cannot be read, to
    /// something that must not be repeated, leaves the outcome open: it was done, and its id is
    /// lost.
    pub(crate) async fn answer<I>(
        &self,
        call: &Call,
        parse: impl Fn(&Value) -> Result<I, &'static str>,
    ) -> Result<I, GraphError> {
        let body = self.call(call).await?;
        body.json()
            .and_then(|value| parse(&value).map_err(|problem| unexpected(body.status, problem)))
            .map_err(|error| call.failed(error))
    }

    /// Sends a request that makes something go away; what is not there is gone.
    pub(crate) async fn gone(&self, call: &Call) -> Result<(), GraphError> {
        match self.done(call).await {
            Err(error) if error.is_missing_item() => Ok(()),
            answer => answer,
        }
    }
}

/// A folder's name as it may be sent.
fn folder_name(name: &str) -> Result<&str, GraphError> {
    let name = name.trim();
    if name.is_empty() {
        Err(GraphError::InvalidInput("a folder needs a name"))
    } else if name.chars().count() > MAX_FOLDER_NAME_CHARS {
        Err(GraphError::InvalidInput("the folder's name is too long"))
    } else if name.chars().any(char::is_control) {
        Err(GraphError::InvalidInput(
            "the folder's name has a line break or another control character",
        ))
    } else {
        Ok(name)
    }
}

/// Graph's `emailAddress` of a person.
pub(crate) fn email_address(person: &Mailbox) -> Result<Value, GraphError> {
    let address = text::address(&person.address, 512).ok_or(GraphError::InvalidInput(
        "a person without a usable address",
    ))?;
    let mut value = json!({ "address": address });
    let name = text::one_line(&person.name, 256);
    if !name.is_empty() {
        value["name"] = json!(name);
    }
    Ok(value)
}

/// An `outlookCategory`. The name is the user's own, cleaned for one line all the same.
pub(crate) fn parse_category(item: &Value) -> Result<Category, &'static str> {
    let field = |name: &str| item.get(name).and_then(Value::as_str);
    let id = field("id")
        .and_then(CategoryId::from_stored)
        .ok_or("a category in the answer has no usable id")?;
    let name = field("displayName")
        .map(|name| text::one_line(name, crate::actions::MAX_CATEGORY_CHARS))
        .filter(|name| !name.is_empty())
        .ok_or("a category in the answer has no name")?;
    Ok(Category {
        id,
        name,
        color: field("color").map_or(CategoryColor::NONE, CategoryColor::parse),
    })
}

/// An `inferenceClassificationOverride`.
pub(crate) fn parse_override(item: &Value) -> Result<SenderInference, &'static str> {
    let id = item
        .get("id")
        .and_then(Value::as_str)
        .and_then(SenderInferenceId::from_stored)
        .ok_or("an instruction in the answer has no usable id")?;
    let sender = item
        .get("senderEmailAddress")
        .and_then(|address| messages::mailbox(&json!({ "emailAddress": address })))
        .ok_or("an instruction in the answer has no sender")?;
    let inference = item
        .get("classifyAs")
        .and_then(messages::inference)
        .ok_or("an instruction in the answer does not say where mail goes")?;
    Ok(SenderInference {
        id,
        sender,
        inference,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_outlooks_presets() {
        assert_eq!(CategoryColor::preset(24).unwrap().graph_name(), "preset24");
        assert_eq!(CategoryColor::preset(25), None);
        assert_eq!(CategoryColor::NONE.graph_name(), "none");
        for (name, number) in [
            ("None", None),
            ("none", None),
            ("Preset0", Some(0)),
            ("preset24", Some(24)),
            ("preset25", None),
            ("preset-1", None),
            ("blue", None),
        ] {
            assert_eq!(CategoryColor::parse(name).number(), number, "{name}");
        }
    }

    #[test]
    fn categories_and_instructions_are_read_or_refused() {
        let category = parse_category(
            &json!({"id": "c-1", "displayName": " Project\n\u{202e}expenses ", "color": "preset9"}),
        )
        .unwrap();
        assert_eq!(category.name, "Project expenses");
        assert_eq!(category.color.number(), Some(9));
        assert!(!format!("{category:?}").contains("Project"));
        for bad in [
            json!({}),
            json!({"id": "c-1"}),
            json!({"id": "c-1", "displayName": "\n"}),
            json!({"id": "c 1", "displayName": "x"}),
            json!([]),
        ] {
            assert!(parse_category(&bad).is_err(), "{bad}");
        }
        let who = json!({"name": "Alex", "address": "alex@example.com"});
        let instruction =
            parse_override(&json!({"id": "o-1", "classifyAs": "other", "senderEmailAddress": who}))
                .unwrap();
        assert_eq!(instruction.inference, Inference::Other);
        assert_eq!(instruction.sender.address, "alex@example.com");
        for bad in [
            json!({"classifyAs": "other", "senderEmailAddress": who}),
            json!({"id": "o-1", "classifyAs": "other"}),
            json!({"id": "o-1", "classifyAs": "spam", "senderEmailAddress": who}),
        ] {
            assert!(parse_override(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn names_and_addresses_are_checked_before_they_are_sent() {
        assert_eq!(folder_name(" 2026 ").unwrap(), "2026");
        for bad in ["", " \t", "a\u{7}b", &"x".repeat(256)] {
            assert!(matches!(folder_name(bad), Err(GraphError::InvalidInput(_))));
        }
        let person = |name: &str, address: &str| Mailbox {
            name: name.into(),
            address: address.into(),
        };
        assert_eq!(
            email_address(&person("Alex\nW", " alex@example.com ")).unwrap(),
            json!({"address": "alex@example.com", "name": "Alex W"})
        );
        assert_eq!(
            email_address(&person("", "alex@example.com")).unwrap(),
            json!({"address": "alex@example.com"})
        );
        assert!(email_address(&person("Alex", "")).is_err());
        assert!(email_address(&person("Alex", "a\u{200b}@example.com")).is_err());
    }
}
