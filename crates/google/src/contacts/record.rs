//! A contact as Google keeps it.

use std::fmt;

use my_mail_model::Timestamp;
use serde_json::{Map, Value, json};

use super::card::{ContactCard, ContactField, compared, own_entries};
use super::range::NOT_SHOWN;
use crate::ids::{ContactId, ContactName, GroupId};
use crate::text::timestamp;

/// The word of ours beside a contact.
pub(super) const OUR_KEY: &str = "my-mail";

/// A contact. `Debug` shows neither names nor addresses.
#[derive(Clone, PartialEq)]
pub struct ContactRecord {
    /// Its id.
    pub id: ContactId,
    /// Ids it had before: "Any former resource names this person has had". What is stored under one of them is
    /// this contact.
    pub earlier_ids: Vec<ContactId>,
    /// Its version.
    pub version: String,
    /// What it says.
    pub card: ContactCard,
    /// Fields that cannot be changed as not all of them could be read. Of those Google shortened in a list, the
    /// contact read by itself ([`ContactsClient::contact`](crate::ContactsClient::contact)) has all.
    pub in_part: Vec<ContactField>,
    /// The groups it is in, [`GroupId::my_contacts`] among them.
    pub groups: Vec<GroupId>,
    /// The name my-mail gave it when it was made.
    pub made_as: Option<ContactName>,
    /// When it last changed.
    pub modified_at: Option<Timestamp>,
    source: Map<String, Value>,
    raw: Map<String, Value>,
}

impl fmt::Debug for ContactRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContactRecord")
            .field("id", &self.id)
            .field("card", &self.card)
            .field("in_part", &self.in_part)
            .field("groups", &self.groups.len())
            .finish_non_exhaustive()
    }
}

/// One entry of a list of people.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Entry {
    Contact(Box<ContactRecord>),
    Deleted(ContactId),
    /// It is there and cannot be read.
    Unreadable(Option<ContactId>),
}

/// Reads a person.
pub(crate) fn parse(value: Value, is_from_list: bool) -> Entry {
    let Value::Object(raw) = value else {
        return Entry::Unreadable(None);
    };
    let Some(id) = raw
        .get("resourceName")
        .and_then(Value::as_str)
        .and_then(ContactId::new)
    else {
        return Entry::Unreadable(None);
    };
    let about = raw.get("metadata").unwrap_or(&Value::Null);
    if about["deleted"] == true {
        return Entry::Deleted(id);
    }
    // "metadata.sources … with a CONTACT source"; its etag is the version a change is made on.
    let source = about["sources"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|source| source["type"] == "CONTACT")
        .and_then(Value::as_object);
    let Some(source) = source.filter(|source| source.get("etag").is_some_and(Value::is_string))
    else {
        return Entry::Unreadable(Some(id));
    };
    let ids = |list: &Value| -> Vec<ContactId> {
        let names = list
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        names.filter_map(ContactId::new).take(100).collect()
    };
    let groups = raw
        .get("memberships")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    let words = raw
        .get("clientData")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    let (card, in_part) = ContactCard::read(&raw, is_from_list);
    Entry::Contact(Box::new(ContactRecord {
        earlier_ids: ids(&about["previousResourceNames"]),
        version: source["etag"].as_str().unwrap_or_default().to_owned(),
        card,
        in_part,
        groups: groups
            .filter_map(|group| {
                group["contactGroupMembership"]["contactGroupResourceName"].as_str()
            })
            .filter_map(GroupId::new)
            .collect(),
        made_as: words
            .filter(|word| word["key"] == OUR_KEY)
            .find_map(|word| ContactName::from_stored(word["value"].as_str()?)),
        modified_at: timestamp(source.get("updateTime")),
        source: source.clone(),
        id,
        raw,
    }))
}

impl ContactRecord {
    /// Whether it is a favourite.
    #[must_use]
    pub fn is_starred(&self) -> bool {
        self.groups.contains(&GroupId::starred())
    }

    /// What it has and [`ContactRecord::card`] does not say, by Google's names of the fields. What Google says to nobody is not among it:
    /// under which name the contact is filed (`fileAses`).
    #[must_use]
    pub fn not_shown(&self) -> Vec<&'static str> {
        let has = |name: &&str| !own_entries(self.raw.get(*name)).is_empty();
        NOT_SHOWN.into_iter().filter(has).collect()
    }

    /// Everything Google said of it, to be stored; read again with [`ContactRecord::from_stored`].
    #[must_use]
    pub fn to_stored(&self) -> String {
        json!({"in_part": !self.in_part.is_empty(), "person": self.raw}).to_string()
    }

    /// A contact stored with [`ContactRecord::to_stored`]. `None` for anything else.
    #[must_use]
    pub fn from_stored(text: &str) -> Option<Self> {
        let mut stored: Value = serde_json::from_str(text).ok()?;
        let person = stored.get_mut("person")?.take();
        match parse(person, stored["in_part"].as_bool()?) {
            Entry::Contact(contact) => Some(*contact),
            _ => None,
        }
    }

    /// Says what `from` says in these fields, and nothing else of it. It keeps its own version.
    pub fn take_over(&mut self, fields: &[ContactField], from: &Self) {
        for field in fields {
            let name = field.google_name();
            match from.raw.get(name) {
                Some(entries) => drop(self.raw.insert(name.to_owned(), entries.clone())),
                None => drop(self.raw.remove(name)),
            }
        }
        let says = |field: &ContactField| if fields.contains(field) { from } else { &*self };
        let in_part = ContactField::ALL.into_iter();
        let in_part = in_part.filter(|field| says(field).in_part.contains(field));
        let in_part = in_part.collect();
        self.card = ContactCard::read(&self.raw, false).0;
        self.in_part = in_part;
    }

    pub(super) fn raw(&self) -> &Map<String, Value> {
        &self.raw
    }

    /// The source a change names: "the request body must include … `person.metadata.sources` … for the contact to
    /// be updated".
    pub(super) fn source(&self) -> Value {
        json!({"type": "CONTACT", "id": self.source.get("id"), "etag": self.version})
    }

    /// Whether `field` says something else in `other`, read here or not.
    pub(super) fn differs_in(&self, field: ContactField, other: &Self) -> bool {
        self.version != other.version && compared(&self.raw, field) != compared(&other.raw, field)
    }

    /// Which fields say something else in `other`.
    pub(super) fn differences(&self, other: &Self) -> Vec<ContactField> {
        let all = ContactField::ALL.into_iter();
        all.filter(|field| self.differs_in(*field, other)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_fields_that_are_named_are_taken_over() {
        let read = |names: Value, notes: Value| {
            let person = json!({
                "resourceName": "people/c1", "metadata": {"sources": [{"type": "CONTACT", "id": "1", "etag": "c"}]},
                "names": names, "biographies": notes
            });
            match parse(person, true) {
                Entry::Contact(contact) => *contact,
                other => panic!("{other:?}"),
            }
        };
        let first = read(json!([{"givenName": "Ann"}]), json!([{"value": "seen"}]));
        let answer = read(json!([{"givenName": "Bea"}]), json!([{"value": "theirs"}]));
        let mut seen = first.clone();
        seen.take_over(&[ContactField::Name], &answer);
        assert_eq!(seen.raw.get("names"), answer.raw.get("names"));
        assert_eq!(seen.raw.get("biographies"), first.raw.get("biographies"));
        let both = read(json!([{"givenName": "Bea"}]), json!([{"value": "seen"}]));
        assert_eq!(seen.card, both.card);
        // What the answer says nothing of is empty.
        let mut empty = answer.clone();
        empty.raw.remove("biographies");
        seen.take_over(&[ContactField::Notes], &empty);
        assert_eq!(seen.raw.get("biographies"), None);
    }

    #[test]
    fn what_the_card_does_not_say_is_named() {
        let person = json!({
            "resourceName": "people/c1", "metadata": {"sources": [{"type": "CONTACT", "id": "1", "etag": "c"}]},
            "names": [{"givenName": "Ann"}], "sipAddresses": [{"value": "sip:ann@example.com"}], "locales": [],
            "genders": [{"value": "female", "metadata": {"source": {"type": "PROFILE", "id": "9"}}}],
            "calendarUrls": [{"url": "https://example.com/ann.ics", "metadata": {"source": {"type": "CONTACT", "id": "1"}}}]
        });
        let Entry::Contact(contact) = parse(person, true) else {
            panic!("a contact");
        };
        // What a profile says is not the contact's.
        assert_eq!(contact.not_shown(), ["calendarUrls", "sipAddresses"]);
        let stored = ContactRecord::from_stored(&contact.to_stored()).unwrap();
        assert_eq!(stored.not_shown(), contact.not_shown());
    }

    #[test]
    fn a_person_is_a_contact_deleted_or_unreadable() {
        let sources = json!([{"type": "PROFILE", "id": "9", "etag": "p"}, {"type": "CONTACT", "id": "1", "etag": "c", "updateTime": "2026-12-01T10:00:00.5Z"}]);
        let person = json!({
            "resourceName": "people/c1", "etag": "%whole",
            "metadata": {"sources": sources, "previousResourceNames": ["people/c0", 7]},
            "names": [{"givenName": "Lena"}],
            "memberships": [{"contactGroupMembership": {"contactGroupResourceName": "contactGroups/starred"}}, {"domainMembership": {"inViewerDomain": true}}],
            "clientData": [{"key": "other", "value": "x"}, {"key": "my-mail", "value": "abc"}]
        });
        let Entry::Contact(contact) = parse(person, true) else {
            panic!("a contact");
        };
        assert!(contact.is_starred() && contact.groups.len() == 1);
        assert_eq!(
            (contact.version.as_str(), contact.earlier_ids.len()),
            ("c", 1)
        );
        assert_eq!(contact.made_as.as_ref().unwrap().as_str(), "abc");
        assert_eq!(
            contact.source(),
            json!({"type": "CONTACT", "id": "1", "etag": "c"})
        );
        assert_eq!(
            ContactRecord::from_stored(&contact.to_stored()),
            Some(*contact.clone())
        );
        assert!(!format!("{contact:?}").contains("Lena"));
        let id = ContactId::new("people/c1").unwrap();
        let gone = json!({"resourceName": "people/c1", "metadata": {"deleted": true}});
        assert_eq!(parse(gone, true), Entry::Deleted(id.clone()));
        let bare = json!({"resourceName": "people/c1"});
        assert_eq!(parse(bare, true), Entry::Unreadable(Some(id)));
        for bad in [json!({"resourceName": "x"}), json!(1), json!({})] {
            assert_eq!(parse(bad, true), Entry::Unreadable(None));
        }
        assert_eq!(ContactRecord::from_stored("{}"), None);
    }
}
