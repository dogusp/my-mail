//! A contact as Graph has it.

use my_mail_model::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::card::{ContactCard, ContactField};
use super::folders::ContactFolderId;
use crate::folders::MAX_ID_LEN;
use crate::text;

/// A contact's id: opaque, and the same for as long as the contact exists, in whatever folder ("immutable").
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContactId(String);

impl ContactId {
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

/// A contact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactRecord {
    /// Its id.
    pub id: ContactId,
    /// Its version, which changes with everything about it, the picture too.
    pub change_key: Option<String>,
    /// The folder it is in.
    pub folder: Option<ContactFolderId>,
    /// What it says.
    pub card: ContactCard,
    /// Fields that hold more than was read, or something that could not be. They are shown as far as they are
    /// known and cannot be changed: what is missing would be lost.
    pub in_part: Vec<ContactField>,
    /// Groups whose names are written in another way than they are read, with two spaces for one: written back they stay so.
    #[serde(default)]
    pub(super) groups_as_written: Vec<String>,
    /// When it was made.
    #[serde(with = "crate::stored::moment")]
    pub created: Option<Timestamp>,
    /// When it was changed last.
    #[serde(with = "crate::stored::moment")]
    pub modified: Option<Timestamp>,
}

impl ContactRecord {
    /// Says what `from` says in these fields, and nothing else of it. It keeps its own version.
    pub fn take_over(&mut self, fields: &[ContactField], from: &Self) {
        for field in fields {
            self.card.take_over(*field, &from.card);
        }
        self.in_part.retain(|field| !fields.contains(field));
        let cut = from.in_part.iter().filter(|field| fields.contains(field));
        self.in_part.extend(cut);
        if fields.contains(&ContactField::Groups) {
            self.groups_as_written.clone_from(&from.groups_as_written);
        }
    }
}

/// `$select` for a [`ContactRecord`].
pub(super) fn select() -> String {
    let fields = ContactField::ALL.iter().map(|field| field.graph_name());
    let own = [
        "changeKey",
        "parentFolderId",
        "createdDateTime",
        "lastModifiedDateTime",
    ];
    own.into_iter().chain(fields).collect::<Vec<_>>().join(",")
}

/// Whether a contact came with everything that was asked for. Of a changed one Graph promises "at least the
/// updated properties"; what is left out is not empty, it is unsaid.
pub(super) fn is_whole(contact: &Value) -> bool {
    ContactField::ALL
        .iter()
        .all(|field| contact.get(field.graph_name()).is_some())
}

pub(crate) fn parse_contact(contact: &Value) -> Result<ContactRecord, &'static str> {
    let object = contact
        .as_object()
        .ok_or("a contact in the answer is not an object")?;
    let id = contact["id"]
        .as_str()
        .and_then(ContactId::from_stored)
        .ok_or("a contact in the answer has no usable id")?;
    let time = |name: &str| contact[name].as_str().and_then(text::parse_timestamp);
    let (card, in_part) = ContactCard::read(object);
    let groups = contact["categories"].as_array().into_iter().flatten();
    let groups = groups.filter_map(Value::as_str);
    let groups_as_written = groups
        .filter(|name| !card.groups.iter().any(|group| group == name))
        .take(card.groups.len())
        .map(str::to_owned)
        .collect();
    Ok(ContactRecord {
        id,
        change_key: contact["changeKey"]
            .as_str()
            .and_then(|key| text::identifier(key, MAX_ID_LEN)),
        folder: contact["parentFolderId"]
            .as_str()
            .and_then(ContactFolderId::from_stored),
        card,
        in_part,
        groups_as_written,
        created: time("createdDateTime"),
        modified: time("lastModifiedDateTime"),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_contact_needs_only_its_id() {
        let contact = parse_contact(&json!({"id": "c1"})).unwrap();
        assert_eq!(contact.card, ContactCard::default());
        assert_eq!(
            (contact.change_key, contact.folder, contact.modified),
            (None, None, None)
        );
        for bad in [
            json!({}),
            json!({"id": ""}),
            json!({"id": 4}),
            json!("c1"),
            json!(null),
        ] {
            assert!(parse_contact(&bad).is_err());
        }
    }

    #[test]
    fn a_contact_that_leaves_a_field_out_is_not_whole() {
        let names = select();
        let mut contact: serde_json::Map<String, Value> = names
            .split(',')
            .map(|name| (name.to_owned(), Value::Null))
            .collect();
        assert!(is_whole(&Value::Object(contact.clone())));
        contact.remove("mobilePhone");
        assert!(!is_whole(&Value::Object(contact)));
    }
}
