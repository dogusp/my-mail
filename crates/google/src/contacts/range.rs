//! All contacts, and what changed since last time.
//!
//! <https://developers.google.com/people/api/rest/v1/people.connections/list>,
//! <https://developers.google.com/people/v1/contacts> (read 2026-12-23).

use std::collections::HashMap;

use my_mail_gmail::service::ServiceRequest;
use my_mail_gmail::{AccessTokens, ErrorKind};
use reqwest::Method;
use serde_json::Value;

use super::card::ContactField;
use super::record::{ContactRecord, Entry, parse};
use crate::client::{ContactsClient, all_pages, if_there, take_list};
use crate::error::{GoogleError, Service};
use crate::ids::{ContactId, Cursor};

/// Something that changed among the contacts.
#[derive(Debug, Clone, PartialEq)]
pub enum ContactChange {
    /// It is new or different. It may have had another id ([`ContactRecord::earlier_ids`]).
    Upsert(Box<ContactRecord>),
    /// It is gone.
    Removed(ContactId),
    /// It is there and cannot be read: what is stored of it is old.
    Unreadable(ContactId),
}

/// What changed since the last round.
#[derive(Debug, Clone, PartialEq)]
pub struct ContactRound {
    /// The changes. What comes twice stands here once, as it was said last.
    pub changes: Vec<ContactChange>,
    /// It is everybody there is: who is stored and not among [`ContactRound::changes`] is gone, **unless**
    /// [`ContactRound::unnamed`] is above zero.
    pub is_full: bool,
    /// So many entries did not even say whom they are about.
    pub unnamed: usize,
    /// Where the next round begins. Store it together with the changes, never before them. Google keeps it
    /// for seven days after the last full round.
    pub cursor: Cursor,
}

/// What a contact can have beside the card. `fileAs`, too, but `fileAses` is no value of `personFields`: asked for it, Google
/// refuses everything.
pub(super) const NOT_SHOWN: [&str; 10] = [
    "calendarUrls",
    "externalIds",
    "genders",
    "interests",
    "locales",
    "locations",
    "miscKeywords",
    "occupations",
    "sipAddresses",
    "skills",
];

/// Everything that is read of a person: the fields of the card, what is needed to change them, and what a contact has beside it.
pub(super) fn fields() -> String {
    let mut fields: Vec<&str> = ContactField::ALL
        .iter()
        .map(|field| field.google_name())
        .collect();
    fields.extend(["metadata", "memberships", "clientData"]);
    // To name them where a contact is written into a file.
    fields.extend(NOT_SHOWN);
    fields.join(",")
}

/// Asks for the contact's own data only: a profile's is not the user's to change.
pub(super) fn reading(request: ServiceRequest) -> ServiceRequest {
    request
        .query("personFields", &fields())
        .query("sources", "READ_SOURCE_TYPE_CONTACT")
}

impl<T: AccessTokens> ContactsClient<T> {
    /// What changed since `cursor`; everybody when there is none.
    ///
    /// "Writes may have a propagation delay of several minutes for sync requests": what my-mail changed itself
    /// may still come as it was before. Compare [`ContactRecord::modified_at`], and keep the newer one.
    ///
    /// # Errors
    ///
    /// [`GoogleError::CursorExpired`] when Google does not know any more what changed: call it without a cursor.
    /// Any other [`GoogleError`]: the cursor stays good.
    pub async fn contact_round(
        &self,
        cursor: Option<&Cursor>,
    ) -> Result<ContactRound, GoogleError> {
        // "When the pageToken or syncToken is specified, all other request parameters must match the first
        // call."
        let ask = |page: Option<String>| {
            let request = self
                .service
                .request(Method::GET, ["people", "me", "connections"]);
            let mut request = reading(request)
                .query("pageSize", "1000")
                .query("requestSyncToken", "true");
            if let Some(cursor) = cursor {
                request = request.query("syncToken", cursor.as_str());
            }
            if let Some(page) = page {
                request = request.query("pageToken", &page);
            }
            self.json(request)
        };
        let mut changes: Vec<ContactChange> = Vec::new();
        let mut known: HashMap<ContactId, usize> = HashMap::new();
        let mut unnamed = 0;
        let mut keep = |id: ContactId, change: ContactChange| {
            if let Some(at) = known.get(&id) {
                changes[*at] = change;
            } else {
                known.insert(id, changes.len());
                changes.push(change);
            }
        };
        let last = all_pages(Service::Contacts, ask, |page| {
            for item in take_list(Service::Contacts, page, "connections")? {
                match parse(item, true) {
                    Entry::Contact(contact) => {
                        keep(contact.id.clone(), ContactChange::Upsert(contact));
                    }
                    Entry::Deleted(id) => keep(id.clone(), ContactChange::Removed(id)),
                    Entry::Unreadable(Some(id)) => keep(id.clone(), ContactChange::Unreadable(id)),
                    Entry::Unreadable(None) => unnamed += 1,
                }
            }
            Ok(())
        })
        .await
        .map_err(|error| expired(error, cursor.is_some()))?;
        let next = last.get("nextSyncToken").and_then(Value::as_str);
        Ok(ContactRound {
            changes,
            is_full: cursor.is_none(),
            unnamed,
            cursor: next
                .and_then(Cursor::new)
                .ok_or(GoogleError::UnexpectedAnswer {
                    service: Service::Contacts,
                    problem: "the round does not say where the next one begins",
                })?,
        })
    }

    /// One contact as it is now, whole; `None` when it is not there (any more).
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`].
    pub async fn contact(&self, id: &ContactId) -> Result<Option<ContactRecord>, GoogleError> {
        let request = self.service.request(Method::GET, ["people", id.last()]);
        let Some(answer) = if_there(self.json(reading(request)).await)? else {
            return Ok(None);
        };
        match parse(answer, false) {
            Entry::Contact(contact) => Ok(Some(*contact)),
            Entry::Deleted(_) => Ok(None),
            Entry::Unreadable(_) => Err(UNREADABLE),
        }
    }
}

pub(super) const UNREADABLE: GoogleError = GoogleError::UnexpectedAnswer {
    service: Service::Contacts,
    problem: "the contact cannot be read",
};

/// "A request with an expired sync token will get an error with an google.rpc.ErrorInfo with reason
/// `EXPIRED_SYNC_TOKEN`"; Google's own sample looks for `410`. As with the calendar, a token that is called
/// bad is no better.
fn expired(error: GoogleError, has_cursor: bool) -> GoogleError {
    let is_expired = error.has_reason("EXPIRED_SYNC_TOKEN")
        || matches!(error.status(), Some(400 | 410)) && error.kind() != ErrorKind::Throttled;
    match error.service_error() {
        Some(answer) if has_cursor && is_expired => GoogleError::CursorExpired {
            service: Service::Contacts,
            error: answer.clone(),
        },
        _ => error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_a_contact_can_have_is_asked_for_once() {
        let asked = fields();
        let asked: Vec<&str> = asked.split(',').collect();
        for name in ["names", "memberships", "sipAddresses", "calendarUrls"] {
            assert!(asked.contains(&name), "{name}");
        }
        let once: std::collections::HashSet<_> = asked.iter().collect();
        assert_eq!(once.len(), asked.len());
        // Google has no such value, and one it does not know makes it refuse the whole question.
        assert!(!asked.contains(&"fileAses"));
    }
}
