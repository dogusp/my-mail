//! Groups of contacts and favourites. What Google's pages call a label is a group here, and a star is being in
//! the group `starred`.
//!
//! <https://developers.google.com/people/api/rest/v1/contactGroups>, `…/contactGroups.members/modify` (read
//! 2026-12-23).

use std::fmt;

use my_mail_gmail::{AccessTokens, ErrorKind};
use reqwest::Method;
use serde_json::{Value, json};

use crate::client::{ContactsClient, all_pages, if_there, object, take_list};
use crate::error::{GoogleError, Service};
use crate::ids::{ContactId, GroupId};
use crate::text::{MAX_LINE, line, one_line};

/// "The maximum number of contacts that can be added and removed … is 1000."
const MOST_AT_ONCE: usize = 1_000;
/// The most members of a group asked for: more than an account can have contacts.
const MAX_MEMBERS: &str = "100000";

/// A group the user made. `Debug` does not show its name.
#[derive(Clone, PartialEq, Eq)]
pub struct Group {
    /// Its id.
    pub id: GroupId,
    /// Its version.
    pub version: String,
    /// Its name.
    pub name: String,
    /// How many are in it.
    pub count: u64,
}

impl fmt::Debug for Group {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Group")
            .field("id", &self.id)
            .field("count", &self.count)
            .finish_non_exhaustive()
    }
}

/// The user's groups. Those Google has by itself (`friends`, `family`, …; all but
/// [`GroupId::my_contacts`] and [`GroupId::starred`] are out of use) are not among them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Groups {
    /// Each of them.
    pub all: Vec<Group>,
    /// So many more are there and cannot be read.
    pub unreadable: usize,
}

/// What became of putting people into a group and taking them out.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MembershipAnswer {
    /// These are not there any more.
    pub gone: Vec<ContactId>,
    /// These stayed: it is the last group they are in, and a contact is in one at least.
    pub kept: Vec<ContactId>,
}

fn is_the_users(value: &Value) -> bool {
    value["groupType"] == "USER_CONTACT_GROUP"
}

fn read(value: &Value) -> Option<Group> {
    let raw = value.as_object()?;
    Some(Group {
        id: GroupId::new(raw.get("resourceName")?.as_str()?)?,
        version: raw
            .get("etag")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        name: Some(line(raw, "name")).filter(|name| !name.is_empty())?,
        // "Total number of contacts"; left out when there is nobody.
        count: raw.get("memberCount").and_then(Value::as_u64).unwrap_or(0),
    })
}

const UNREADABLE: GoogleError = GoogleError::UnexpectedAnswer {
    service: Service::Contacts,
    problem: "the group cannot be read",
};
const NOT_THE_USERS: GoogleError = GoogleError::InvalidInput("not a group the user made");

fn checked_name(name: &str) -> Result<String, GoogleError> {
    let name = one_line(name, MAX_LINE);
    if name.is_empty() {
        return Err(GoogleError::InvalidInput("a group needs a name"));
    }
    Ok(name)
}

impl<T: AccessTokens> ContactsClient<T> {
    /// Every group the user made.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`].
    pub async fn groups(&self) -> Result<Groups, GoogleError> {
        let ask = |page: Option<String>| {
            let mut request = self
                .service
                .request(Method::GET, ["contactGroups"])
                .query("pageSize", "1000")
                .query("groupFields", "name,groupType,memberCount,metadata");
            if let Some(page) = page {
                request = request.query("pageToken", &page);
            }
            self.json(request)
        };
        let mut found = Groups::default();
        all_pages(Service::Contacts, ask, |page| {
            for item in take_list(Service::Contacts, page, "contactGroups")? {
                if item["metadata"]["deleted"] == true
                    || item["groupType"] == "SYSTEM_CONTACT_GROUP"
                {
                    continue;
                }
                match read(&item).filter(|_| is_the_users(&item)) {
                    Some(group) => {
                        found.all.retain(|known| known.id != group.id);
                        found.all.push(group);
                    }
                    None => found.unreadable += 1,
                }
            }
            Ok(())
        })
        .await?;
        Ok(found)
    }

    /// A group the user made as it is now, with the raw answer.
    async fn group(
        &self,
        id: &GroupId,
        members: &str,
    ) -> Result<Option<(Group, Value)>, GoogleError> {
        let request = self
            .service
            .request(Method::GET, ["contactGroups", id.last()])
            .query("maxMembers", members)
            .query("groupFields", "name,groupType,memberCount,metadata");
        let Some(answer) = if_there(self.json(request).await)? else {
            return Ok(None);
        };
        if answer["metadata"]["deleted"] == true {
            return Ok(None);
        }
        Ok(Some((read(&answer).ok_or(UNREADABLE)?, answer)))
    }

    /// Who is in a group, [`GroupId::starred`] too; `None` when it is not there.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`], also when Google names fewer people than it counts: a message to the group would
    /// miss somebody.
    pub async fn members(&self, id: &GroupId) -> Result<Option<Vec<ContactId>>, GoogleError> {
        let Some((group, answer)) = self.group(id, MAX_MEMBERS).await? else {
            return Ok(None);
        };
        let names = answer["memberResourceNames"]
            .as_array()
            .into_iter()
            .flatten();
        let members: Vec<ContactId> = names
            .filter_map(Value::as_str)
            .filter_map(ContactId::new)
            .collect();
        if u64::try_from(members.len()).unwrap_or(u64::MAX) < group.count {
            return Err(GoogleError::UnexpectedAnswer {
                service: Service::Contacts,
                problem: "not everybody in the group is named",
            });
        }
        Ok(Some(members))
    }

    /// Makes a group, or gives the one of that name: "created contact group names must be unique to the
    /// users contact groups". So it may be called again after a lost answer.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`].
    pub async fn create_group(&self, name: &str) -> Result<Group, GoogleError> {
        let name = checked_name(name)?;
        let request = self
            .service
            .request(Method::POST, ["contactGroups"])
            .body(&json!({"contactGroup": {"name": name}, "readGroupFields": "name,groupType,memberCount"}))
            .never_twice();
        let _turn = self.writing.lock().await;
        let error = match self.json(request).await {
            Ok(answer) => return read(&answer).ok_or(UNREADABLE.in_doubt()),
            Err(error) => error,
        };
        if !matches!(
            error.kind(),
            ErrorKind::AlreadyExists | ErrorKind::OutcomeUnknown
        ) {
            return Err(error);
        }
        let groups = self
            .groups()
            .await
            .map(|groups| groups.all)
            .unwrap_or_default();
        groups
            .into_iter()
            .find(|group| group.name == name)
            .ok_or(error)
    }

    /// Gives a group another name. `None` when it is not there.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`]; [`ErrorKind::AlreadyExists`] when another one has the name.
    pub async fn rename_group(
        &self,
        id: &GroupId,
        name: &str,
    ) -> Result<Option<Group>, GoogleError> {
        let name = checked_name(name)?;
        let _turn = self.writing.lock().await;
        let Some((group, answer)) = self.group(id, "0").await? else {
            return Ok(None);
        };
        if !is_the_users(&answer) {
            return Err(NOT_THE_USERS);
        }
        // Setting the same name twice is setting it once. Only the name is written.
        let request = self
            .service
            .request(Method::PUT, ["contactGroups", id.last()])
            .body(&json!({
                "contactGroup": {"resourceName": id.as_str(), "etag": group.version, "name": name},
                "updateGroupFields": "name",
                "readGroupFields": "name,groupType,memberCount",
            }));
        match if_there(self.json(request).await)? {
            Some(answer) => read(&answer).map(Some).ok_or(UNREADABLE),
            None => Ok(None),
        }
    }

    /// Deletes a group. **The people in it stay.**
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`].
    pub async fn delete_group(&self, id: &GroupId) -> Result<(), GoogleError> {
        let _turn = self.writing.lock().await;
        let Some((_, answer)) = self.group(id, "0").await? else {
            return Ok(());
        };
        if !is_the_users(&answer) {
            return Err(NOT_THE_USERS);
        }
        let request = self
            .service
            .request(Method::DELETE, ["contactGroups", id.last()])
            .query("deleteContacts", "false");
        if_there(self.json(request).await).map(drop)
    }

    /// Puts people into a group and takes others out, those named and nobody else.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`]; it may be called again.
    pub async fn change_members(
        &self,
        id: &GroupId,
        add: &[ContactId],
        remove: &[ContactId],
    ) -> Result<MembershipAnswer, GoogleError> {
        if *id == GroupId::my_contacts() && !remove.is_empty() {
            return Err(GoogleError::InvalidInput(
                "who is taken out of the contacts is no contact any more",
            ));
        }
        let changes: Vec<(&ContactId, bool)> = add
            .iter()
            .map(|who| (who, true))
            .chain(remove.iter().map(|who| (who, false)))
            .collect();
        let path = format!("{}/members:modify", id.last());
        let mut found = MembershipAnswer::default();
        let _turn = self.writing.lock().await;
        for changes in changes.chunks(MOST_AT_ONCE) {
            let named = |is_added: bool| -> Vec<&str> {
                let some = changes.iter().filter(|(_, added)| *added == is_added);
                some.map(|(who, _)| who.as_str()).collect()
            };
            let segments = ["contactGroups"].into_iter().chain(path.split('/'));
            let request = self.service.request(Method::POST, segments).body(&json!({
                "resourceNamesToAdd": named(true),
                "resourceNamesToRemove": named(false),
            }));
            let answer = object(Service::Contacts, self.json(request).await?)?;
            let people = |name: &str| {
                let list = answer
                    .get(name)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten();
                list.filter_map(Value::as_str).filter_map(ContactId::new)
            };
            found.gone.extend(people("notFoundResourceNames"));
            found
                .kept
                .extend(people("canNotRemoveLastContactGroupResourceNames"));
        }
        Ok(found)
    }

    /// Makes a contact a favourite, or not one any more. `false` when it is not there.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`].
    pub async fn star(&self, id: &ContactId, is_starred: bool) -> Result<bool, GoogleError> {
        let who = std::slice::from_ref(id);
        let (add, remove) = if is_starred {
            (who, &[][..])
        } else {
            (&[][..], who)
        };
        let answer = self
            .change_members(&GroupId::starred(), add, remove)
            .await?;
        Ok(answer.gone.is_empty())
    }
}
