//! Reading contacts: all of a folder, what changed since, and one.
//!
//! <https://learn.microsoft.com/graph/api/contact-delta>, `contact-get`, and the guide to delta queries (read
//! 2026-12-23).
//!
//! - Changes are followed **folder by folder**. A contact that is moved is removed in one and new in the other,
//!   with the same id: [`ContactChange::Removed`] is about that folder only.
//! - How long a link lives is not fixed ("dependent on the size of the internal delta token cache"). One that expired
//!   ends in [`ErrorKind::DeltaExpired`](crate::ErrorKind::DeltaExpired): read the folder again from
//!   [`ContactDelta::Start`], and take out what that round did not bring.

use std::collections::HashSet;

use serde_json::Value;

use super::folders::{ContactFolderId, ContactPlace};
use super::record::{ContactId, ContactRecord, is_whole, parse_contact, select};
use crate::client::{GraphClient, IMMUTABLE_IDS, makes_no_sense, unexpected};
use crate::delta::{DeltaLink, NextLink, Page, PageNext, RemovalReason, Round};
use crate::error::GraphError;
use crate::pages::parse_object;
use crate::tokens::AccessTokens;

/// The most pages of a round.
const MAX_ROUND_PAGES: usize = 10_000;
/// The most changes of a round.
const MAX_ROUND_CHANGES: usize = 500_000;

/// Something that changed in a folder of contacts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContactChange {
    /// A contact is new or changed; this is all of it.
    Upsert(Box<ContactRecord>),
    /// A contact changed, and the answer did not say all of it: ask for it ([`GraphClient::contact`]).
    /// [`GraphClient::contact_round`] has done so.
    Incomplete(ContactId),
    /// A contact that is new or changed makes no sense. What is stored of it is old; it is said once, and not
    /// again before it changes.
    Unreadable {
        /// Which, if that much could be read.
        id: Option<ContactId>,
    },
    /// A contact is not in this folder any more.
    Removed {
        /// Which.
        id: ContactId,
        /// Why, if it was said.
        reason: RemovalReason,
    },
}

impl ContactChange {
    /// The contact it is about, unless not even that could be read.
    #[must_use]
    pub fn id(&self) -> Option<&ContactId> {
        match self {
            Self::Upsert(record) => Some(&record.id),
            Self::Incomplete(id) | Self::Removed { id, .. } => Some(id),
            Self::Unreadable { id } => id.as_ref(),
        }
    }
}

/// Where a round of changes begins or goes on.
#[derive(Debug, Clone, Copy)]
pub enum ContactDelta<'a> {
    /// Everything in a folder, and from then on what changes.
    Start(&'a ContactFolderId),
    /// The next page of a round.
    Next(&'a NextLink<ContactChange>),
    /// What changed since the round that ended with this link.
    Resume(&'a DeltaLink<ContactChange>),
}

/// As [`parse_change`]; what makes no sense is said to be so, and the rest of the round is not lost for it.
#[allow(
    clippy::unnecessary_wraps,
    reason = "what a page of changes is read with"
)]
fn read_change(contact: &Value) -> Result<ContactChange, &'static str> {
    Ok(
        parse_change(contact).unwrap_or_else(|_| ContactChange::Unreadable {
            id: contact["id"].as_str().and_then(ContactId::from_stored),
        }),
    )
}

pub(crate) fn parse_change(contact: &Value) -> Result<ContactChange, &'static str> {
    if let Some(removed) = contact.get("@removed") {
        let id = contact["id"].as_str().and_then(ContactId::from_stored);
        return Ok(ContactChange::Removed {
            id: id.ok_or("a removed contact in the answer has no usable id")?,
            reason: RemovalReason::from_annotation(removed),
        });
    }
    let record = parse_contact(contact)?;
    Ok(if is_whole(contact) {
        ContactChange::Upsert(Box::new(record))
    } else {
        ContactChange::Incomplete(record.id)
    })
}

impl<T: AccessTokens> GraphClient<T> {
    /// One page of what is in a folder, or of what changed. A large address book is best stored page by page;
    /// [`GraphClient::contact_round`] reads to the end.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; [`ErrorKind::DeltaExpired`](crate::ErrorKind::DeltaExpired) means that the folder must
    /// be read again from [`ContactDelta::Start`].
    pub async fn contact_delta(
        &self,
        from: ContactDelta<'_>,
    ) -> Result<Page<ContactChange>, GraphError> {
        let url = match from {
            ContactDelta::Start(folder) => {
                let place = ContactPlace::Folder(folder.clone());
                let mut url = self.contacts_url(&place, &["delta"]);
                url.query_pairs_mut().append_pair("$select", &select());
                url
            }
            ContactDelta::Next(link) => self.stored(link.url())?,
            ContactDelta::Resume(link) => self.stored(link.url())?,
        };
        self.whole_items_page(url, &[IMMUTABLE_IDS], read_change)
            .await
    }

    /// A whole round of changes of a folder: everything in it (`since` is `None`), or what changed since the
    /// round that ended with that link. The last word on every contact, each said in full.
    ///
    /// # Errors
    ///
    /// As [`GraphClient::contact_delta`]; a round that never ends is [`GraphError::EndlessRound`].
    pub async fn contact_round(
        &self,
        folder: &ContactFolderId,
        since: Option<&DeltaLink<ContactChange>>,
    ) -> Result<Round<ContactChange>, GraphError> {
        let from = since.map_or(ContactDelta::Start(folder), ContactDelta::Resume);
        let mut page = self.contact_delta(from).await?;
        let mut changes = Vec::new();
        let mut seen = HashSet::new();
        let delta_link = loop {
            changes.append(&mut page.changes);
            match page.next {
                PageNext::Done(link) => break link,
                PageNext::More(next) => {
                    if changes.len() > MAX_ROUND_CHANGES
                        || seen.len() + 1 >= MAX_ROUND_PAGES
                        || !seen.insert(next.as_str().to_owned())
                    {
                        return Err(GraphError::EndlessRound);
                    }
                    page = self.contact_delta(ContactDelta::Next(&next)).await?;
                }
            }
        };
        let mut told = HashSet::new();
        changes.reverse();
        changes.retain(|change| change.id().is_none_or(|id| told.insert(id.clone())));
        changes.reverse();
        let place = ContactPlace::Folder(folder.clone());
        let mut whole = Vec::with_capacity(changes.len());
        for change in changes {
            let ContactChange::Incomplete(id) = change else {
                whole.push(change);
                continue;
            };
            // One that is gone meanwhile is left out: the next round says so.
            match self.contact(&place, &id).await {
                Ok(record) => {
                    whole.extend(record.map(|record| ContactChange::Upsert(Box::new(record))));
                }
                Err(error) if makes_no_sense(&error) => {
                    whole.push(ContactChange::Unreadable { id: Some(id) });
                }
                Err(error) => return Err(error),
            }
        }
        Ok(Round {
            changes: whole,
            delta_link,
        })
    }

    /// One contact; `None` when it does not exist (any more).
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found".
    pub async fn contact(
        &self,
        place: &ContactPlace,
        id: &ContactId,
    ) -> Result<Option<ContactRecord>, GraphError> {
        let mut url = self.contacts_url(place, &[id.as_str()]);
        url.query_pairs_mut().append_pair("$select", &select());
        let Some(answer) = self.get_item(url, &[IMMUTABLE_IDS]).await? else {
            return Ok(None);
        };
        parse_object(&answer.bytes)
            .and_then(|contact| parse_contact(&contact))
            .map(Some)
            .map_err(|problem| unexpected(answer.status, problem))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_change_says_what_it_is() {
        let id = ContactId::from_stored("c1").unwrap();
        let removed =
            parse_change(&json!({"id": "c1", "@removed": {"reason": "changed"}})).unwrap();
        assert_eq!(
            removed,
            ContactChange::Removed {
                id: id.clone(),
                reason: RemovalReason::Changed
            }
        );
        let part = parse_change(&json!({"id": "c1", "surname": "Fischer"})).unwrap();
        assert_eq!(part, ContactChange::Incomplete(id));
        for bad in [json!({"@removed": {}}), json!({"surname": "x"}), json!(1)] {
            assert!(parse_change(&bad).is_err());
        }
    }
}
