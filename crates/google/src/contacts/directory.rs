//! The organisation's directory. It is asked only when the user presses for it, and needs a permission of its
//! own ([`Feature::Directory`](crate::Feature::Directory)).
//!
//! <https://developers.google.com/people/api/rest/v1/people/searchDirectoryPeople>,
//! <https://developers.google.com/people/v1/directory> (read 2026-12-23).

use std::fmt;

use my_mail_gmail::AccessTokens;
use my_mail_model::EmailAddress;
use reqwest::Method;
use serde_json::{Map, Value};

use crate::client::{ContactsClient, object, take_list};
use crate::error::{GoogleError, Service};
use crate::text::line;

/// The most people shown for one search.
const MOST: usize = 50;
/// Pages asked for until so many are found; one may be empty.
const MAX_PAGES: usize = 10;

/// Somebody in the directory. `Debug` shows neither name nor address.
#[derive(Clone, PartialEq, Eq)]
pub struct DirectoryPerson {
    /// The name; may be empty.
    pub name: String,
    /// The given name.
    pub given_name: String,
    /// The surname.
    pub surname: String,
    /// The addresses, the main one first; at least one.
    pub emails: Vec<EmailAddress>,
    /// Phone numbers.
    pub phones: Vec<String>,
    /// The company.
    pub company: String,
    /// The department.
    pub department: String,
    /// The job.
    pub job_title: String,
}

impl fmt::Debug for DirectoryPerson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DirectoryPerson")
    }
}

/// Whom the directory has for some words.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DirectoryAnswer {
    /// The people.
    pub people: Vec<DirectoryPerson>,
    /// There are more than these: more letters find fewer.
    pub is_cut: bool,
}

/// The entries of a field, the main one first.
fn entries<'a>(person: &'a Map<String, Value>, field: &str) -> Vec<&'a Map<String, Value>> {
    let entries = person
        .get(field)
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    let mut entries: Vec<&Map<String, Value>> = entries.filter_map(Value::as_object).collect();
    entries.sort_by_key(|entry| {
        !entry
            .get("metadata")
            .is_some_and(|about| about["primary"] == true)
    });
    entries
}

fn read(value: &Value) -> Option<DirectoryPerson> {
    let person = value.as_object()?;
    let part = |field: &str, name: &str| {
        let entries = entries(person, field);
        entries
            .first()
            .map(|entry| line(entry, name))
            .unwrap_or_default()
    };
    let mut emails: Vec<EmailAddress> = Vec::new();
    for entry in entries(person, "emailAddresses") {
        if let Ok(address) = line(entry, "value").parse::<EmailAddress>()
            && !emails.contains(&address)
        {
            emails.push(address);
        }
    }
    let phones = entries(person, "phoneNumbers")
        .into_iter()
        .map(|entry| line(entry, "value"));
    (!emails.is_empty()).then(|| DirectoryPerson {
        name: part("names", "displayName"),
        given_name: part("names", "givenName"),
        surname: part("names", "familyName"),
        emails,
        phones: phones.filter(|phone| !phone.is_empty()).collect(),
        company: part("organizations", "name"),
        department: part("organizations", "department"),
        job_title: part("organizations", "title"),
    })
}

impl<T: AccessTokens> ContactsClient<T> {
    /// Looks for people whose name or address begins with `words`.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`]; [`GoogleError::InvalidInput`] without words: the directory is searched, never
    /// copied. [`ErrorKind::AccessDenied`](my_mail_gmail::ErrorKind::AccessDenied) when the organisation does
    /// not share it, and for an account that belongs to none.
    pub async fn search_directory(&self, words: &str) -> Result<DirectoryAnswer, GoogleError> {
        let words = words.trim();
        if words.is_empty() {
            return Err(GoogleError::InvalidInput("nothing to look for"));
        }
        let mut found = DirectoryAnswer::default();
        let mut page_token: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let mut request = self
                .service
                .request(Method::GET, ["people:searchDirectoryPeople"])
                .query("query", words)
                .query(
                    "readMask",
                    "names,emailAddresses,organizations,phoneNumbers",
                )
                .query("sources", "DIRECTORY_SOURCE_TYPE_DOMAIN_PROFILE")
                .query("sources", "DIRECTORY_SOURCE_TYPE_DOMAIN_CONTACT")
                .query("pageSize", "50");
            if let Some(token) = &page_token {
                request = request.query("pageToken", token);
            }
            let mut page = object(Service::Contacts, self.json(request).await?)?;
            for item in take_list(Service::Contacts, &mut page, "people")? {
                match read(&item) {
                    Some(_) if found.people.len() >= MOST => found.is_cut = true,
                    Some(person) => found.people.push(person),
                    // Nobody one could write to.
                    None => {}
                }
            }
            let next = page.get("nextPageToken").and_then(Value::as_str);
            page_token = next.filter(|next| !next.is_empty()).map(str::to_owned);
            if page_token.is_none() || found.people.len() >= MOST {
                break;
            }
        }
        found.is_cut |= page_token.is_some();
        Ok(found)
    }
}
