//! Making, changing and deleting a contact.
//!
//! <https://developers.google.com/people/api/rest/v1/people/createContact>, `…/updateContact`,
//! `…/deleteContact` (read 2026-12-23).

use my_mail_gmail::{AccessTokens, ErrorKind};
use reqwest::Method;
use serde_json::{Map, Value, json};

use super::card::{ContactCard, ContactField};
use super::range::{UNREADABLE, fields, reading};
use super::record::{ContactRecord, Entry, OUR_KEY, parse};
use crate::client::{ContactsClient, all_pages, if_there, take_list};
use crate::error::{GoogleError, Service};
use crate::ids::{ContactName, GroupId};

/// How often a change is tried again on a newer version before it is given up.
const TRIES: usize = 4;

/// What became of a change.
#[derive(Debug, Clone, PartialEq)]
pub enum ContactOutcome {
    /// It was made; this is the contact now.
    Changed(Box<ContactRecord>),
    /// Nothing was changed: these fields say something else than the user saw. Show them, and call again
    /// with this contact if they still want the change.
    ChangedElsewhere {
        /// The contact now.
        now: Box<ContactRecord>,
        /// What is different and in the way.
        fields: Vec<ContactField>,
    },
    /// It is not there any more, whoever took it away.
    Gone,
}

/// What became of a new contact whose answer was lost.
#[derive(Debug, Clone, PartialEq)]
pub enum SettledContact {
    /// It is there.
    Done(Box<ContactRecord>),
    /// It is not there **yet**: what was written can take "several minutes" to show. Only when this still is so
    /// after ten minutes it was not made, and may be made with the same name.
    NotSeen,
}

impl<T: AccessTokens> ContactsClient<T> {
    /// Makes a contact with the name `name` ([`ContactName::random`], stored beforehand), in `groups` and
    /// among the user's contacts.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`]; [`GoogleError::InvalidInput`] for one that says nothing. After
    /// [`ErrorKind::OutcomeUnknown`] call [`ContactsClient::settle_new_contact`] before anything else: Google does
    /// not notice a second one.
    pub async fn create_contact(
        &self,
        card: &ContactCard,
        groups: &[GroupId],
        name: &ContactName,
    ) -> Result<ContactRecord, GoogleError> {
        let nothing = Map::new();
        let mut person = json!({"clientData": [{"key": OUR_KEY, "value": name.as_str()}]});
        let mut is_empty = true;
        for field in ContactField::ALL {
            let entries = card.value(field, &nothing);
            if !entries.is_empty() {
                is_empty = false;
                person[field.google_name()] = json!(entries);
            }
        }
        if is_empty {
            return Err(GoogleError::InvalidInput("a contact that says nothing"));
        }
        let mut all = vec![GroupId::my_contacts()];
        all.extend(
            groups
                .iter()
                .filter(|group| **group != GroupId::my_contacts())
                .cloned(),
        );
        let memberships: Vec<Value> = all
            .iter()
            .map(|group| json!({"contactGroupMembership": {"contactGroupResourceName": group.as_str()}}))
            .collect();
        person["memberships"] = json!(memberships);
        let request = self.service.request(Method::POST, ["people:createContact"]);
        let request = reading(request).body(&person).never_twice();
        let _turn = self.writing.lock().await;
        match parse(self.json(request).await?, false) {
            Entry::Contact(contact) => Ok(*contact),
            _ => Err(UNREADABLE.in_doubt()),
        }
    }

    /// Looks for a new contact whose answer was lost, by the name it was given. It reads the names of all
    /// contacts.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`]: then it is still not known.
    pub async fn settle_new_contact(
        &self,
        name: &ContactName,
    ) -> Result<SettledContact, GoogleError> {
        let ask = |page: Option<String>| {
            let mut request = self
                .service
                .request(Method::GET, ["people", "me", "connections"])
                .query("personFields", "clientData,metadata")
                .query("sources", "READ_SOURCE_TYPE_CONTACT")
                .query("pageSize", "1000");
            if let Some(page) = page {
                request = request.query("pageToken", &page);
            }
            self.json(request)
        };
        let mut found = None;
        all_pages(Service::Contacts, ask, |page| {
            for item in take_list(Service::Contacts, page, "connections")? {
                if let Entry::Contact(contact) = parse(item, true)
                    && contact.made_as.as_ref() == Some(name)
                {
                    found = Some(contact.id);
                }
            }
            Ok(())
        })
        .await?;
        let contact = match found {
            Some(id) => self.contact(&id).await?,
            None => None,
        };
        Ok(contact.map_or(SettledContact::NotSeen, |contact| {
            SettledContact::Done(Box::new(contact))
        }))
    }

    /// Changes a contact so that it says what `wanted` says. `seen` is the contact as the user saw it: only
    /// the fields in which the two differ are written, and only when nobody else changed one of them.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`]; [`GoogleError::InvalidInput`] for a field that was not read whole
    /// ([`ContactRecord::in_part`]) and for a contact that would say nothing. After
    /// [`ErrorKind::OutcomeUnknown`] calling it again with the same `seen` is safe.
    pub async fn change_contact(
        &self,
        seen: &ContactRecord,
        wanted: &ContactCard,
    ) -> Result<ContactOutcome, GoogleError> {
        let changed = wanted.differences(&seen.card);
        if changed.iter().any(|field| seen.in_part.contains(field)) {
            return Err(GoogleError::InvalidInput(
                "a field that was not read whole cannot be changed",
            ));
        }
        if *wanted == ContactCard::default() {
            return Err(GoogleError::InvalidInput("a contact that says nothing"));
        }
        let _turn = self.writing.lock().await;
        let mut doubt: Option<GoogleError> = None;
        for _ in 0..TRIES {
            let now = match self.contact(&seen.id).await {
                Ok(Some(now)) => now,
                Ok(None) => return Ok(ContactOutcome::Gone),
                // Of a request on its way nobody knows more than before.
                Err(error) => return Err(doubt.unwrap_or(error)),
            };
            // What says so already was written by us, or by somebody who wanted the same.
            let left = wanted.differences(&now.card);
            let to_write: Vec<ContactField> = changed
                .iter()
                .copied()
                .filter(|field| left.contains(field))
                .collect();
            if to_write.is_empty() {
                return Ok(ContactOutcome::Changed(Box::new(now)));
            }
            let in_the_way: Vec<ContactField> = to_write
                .iter()
                .copied()
                .filter(|field| seen.differs_in(*field, &now) || now.in_part.contains(field))
                .collect();
            if !in_the_way.is_empty() {
                return Ok(ContactOutcome::ChangedElsewhere {
                    now: Box::new(now),
                    fields: in_the_way,
                });
            }
            let mut person = json!({
                "resourceName": now.id.as_str(),
                "metadata": {"sources": [now.source()]},
            });
            for field in &to_write {
                person[field.google_name()] = json!(wanted.value(*field, now.raw()));
            }
            let mask: Vec<&str> = to_write.iter().map(|field| field.google_name()).collect();
            let last = format!("{}:updateContact", now.id.last());
            let request = self
                .service
                .request(Method::PATCH, ["people", &last])
                .query("updatePersonFields", &mask.join(","))
                .query("personFields", &fields())
                .query("sources", "READ_SOURCE_TYPE_CONTACT")
                .body(&person)
                .never_twice();
            match self.json(request).await {
                Ok(answer) => match parse(answer, false) {
                    Entry::Contact(contact) => return Ok(ContactOutcome::Changed(contact)),
                    Entry::Deleted(_) => return Ok(ContactOutcome::Gone),
                    Entry::Unreadable(_) => doubt = Some(UNREADABLE.in_doubt()),
                },
                Err(error) if is_stale(&error) => {}
                Err(error) if error.kind() == ErrorKind::OutcomeUnknown => doubt = Some(error),
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    return Ok(ContactOutcome::Gone);
                }
                Err(error) => return Err(doubt.unwrap_or(error)),
            }
        }
        if let Some(doubt) = doubt {
            return Err(doubt);
        }
        match self.contact(&seen.id).await? {
            Some(now) => Ok(ContactOutcome::ChangedElsewhere {
                fields: seen.differences(&now),
                now: Box::new(now),
            }),
            None => Ok(ContactOutcome::Gone),
        }
    }

    /// Deletes a contact, unless it says something else than the user saw. [`ContactOutcome::Gone`] is the
    /// success, and there is no [`ContactOutcome::Changed`].
    ///
    /// Google has no condition for it: a change made in the instant between the look and the deletion goes
    /// with the contact.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`]; it may be called again.
    pub async fn delete_contact(
        &self,
        seen: &ContactRecord,
    ) -> Result<ContactOutcome, GoogleError> {
        let _turn = self.writing.lock().await;
        let Some(now) = self.contact(&seen.id).await? else {
            return Ok(ContactOutcome::Gone);
        };
        let fields = seen.differences(&now);
        if !fields.is_empty() {
            return Ok(ContactOutcome::ChangedElsewhere {
                now: Box::new(now),
                fields,
            });
        }
        let last = format!("{}:deleteContact", seen.id.last());
        let request = self.service.request(Method::DELETE, ["people", &last]);
        if_there(self.json(request).await)?;
        Ok(ContactOutcome::Gone)
    }
}

/// "The server returns a 400 error with reason "failedPrecondition" if person.metadata.sources.etag is
/// different than the contact's etag, which indicates the contact has changed since its data was read."
fn is_stale(error: &GoogleError) -> bool {
    error.has_reason("failedPrecondition") || error.has_reason("FAILED_PRECONDITION")
}
