//! People of the user's organisation, searched when the user asks for it and never while they type: a search sends
//! what was typed to Microsoft.
//!
//! <https://learn.microsoft.com/graph/api/user-list>, `/graph/search-query-parameter`, "Using $search on directory
//! object collections" (read 2026-12-23).
//!
//! - It needs [`DIRECTORY_PERMISSION`], the least there is for it. That shows a "basic profile" and no more:
//!   names and the address, not the job, the department or a phone
//!   (<https://learn.microsoft.com/graph/permissions-reference#userreadbasicall>). Those need `User.Read.All`, to
//!   which an administrator has to agree.
//! - Personal accounts have no directory ("Not supported"), and guests of an organisation may not ask.
//! - Microsoft recommends `POST /search/query` over `/me/people`, which "is in maintenance mode"; both need
//!   `People.Read`, which more organisations hold back.
//! - Names are found by whole words and their beginnings as Microsoft cuts them, addresses by how they begin.

use std::fmt;

use serde_json::Value;

use crate::client::{Call, GraphClient, unexpected};
use crate::error::GraphError;
use crate::messages::{self, Mailbox};
use crate::text;
use crate::tokens::AccessTokens;

/// The permission the directory needs. It is asked for when the user first searches there. Microsoft's reference
/// says `AdminConsentRequired: No`.
pub const DIRECTORY_PERMISSION: &str = "User.ReadBasic.All";
/// The most people asked for ("the maximum page size is 999").
const MOST: u16 = 999;
/// The longest search, in characters.
const MAX_QUERY_CHARS: usize = 255;

/// Somebody of the organisation. `Debug` shows nothing about them.
#[derive(Clone, PartialEq, Eq)]
pub struct DirectoryPerson {
    /// Their name and address.
    pub mailbox: Mailbox,
    /// Their given name.
    pub given_name: String,
    /// Their surname.
    pub surname: String,
}

impl fmt::Debug for DirectoryPerson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DirectoryPerson").finish_non_exhaustive()
    }
}

/// What a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryAnswer {
    /// People with an address, in Microsoft's order.
    pub people: Vec<DirectoryPerson>,
    /// There are more than were asked for: a longer search says whom.
    pub is_cut: bool,
}

impl<T: AccessTokens> GraphClient<T> {
    /// Looks for people of the organisation by their name or address, at most `most` of them.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]: [`GraphError::InvalidInput`] for an empty search;
    /// [`ErrorKind::AccessDenied`](crate::ErrorKind::AccessDenied) without [`DIRECTORY_PERMISSION`], and for guests.
    pub async fn search_directory(
        &self,
        query: &str,
        most: u16,
    ) -> Result<DirectoryAnswer, GraphError> {
        let words = clause(query).ok_or(GraphError::InvalidInput("nothing to search for"))?;
        let mut url = self.inner.config.endpoint.base().clone();
        {
            let Ok(mut path) = url.path_segments_mut() else {
                unreachable!("a checked endpoint can take path segments")
            };
            path.pop_if_empty().push("users");
        }
        url.query_pairs_mut()
            .append_pair(
                "$search",
                &format!("\"displayName:{words}\" OR \"mail:{words}\""),
            )
            .append_pair("$select", "id,displayName,givenName,surname,mail")
            .append_pair("$count", "true")
            .append_pair("$top", &most.clamp(1, MOST).to_string());
        let most = usize::from(most.clamp(1, MOST));
        let ask = |url| Call::get(url).eventual();
        let (people, is_cut) = self.first_items(url, most, ask).await?;
        let people = people
            .iter()
            .filter_map(|person| parse_person(person).transpose())
            .collect::<Result<_, _>>()
            .map_err(|problem| unexpected(200, problem))?;
        Ok(DirectoryAnswer { people, is_cut })
    }
}

/// What was typed as the text of a search clause, which stands in double quotes.
///
/// An ampersand is left out: searches of the directory fail with one
/// (<https://learn.microsoft.com/graph/known-issues>). It is cut from names as a word of its own anyway.
fn clause(query: &str) -> Option<String> {
    let query = text::one_line(&query.replace('&', " "), MAX_QUERY_CHARS);
    (!query.is_empty()).then(|| query.replace('\\', "\\\\").replace('"', "\\\""))
}

/// `None` for somebody without an address: nobody can write to them.
pub(crate) fn parse_person(person: &Value) -> Result<Option<DirectoryPerson>, &'static str> {
    if !person.is_object() {
        return Err("a person in the answer is not an object");
    }
    let mailbox = serde_json::json!({
        "emailAddress": {"name": person["displayName"], "address": person["mail"]}
    });
    let name = |field: &str| text::one_line(person[field].as_str().unwrap_or_default(), 256);
    Ok(messages::mailbox(&mailbox)
        .filter(|mailbox| !mailbox.address.is_empty())
        .map(|mailbox| DirectoryPerson {
            mailbox,
            given_name: name("givenName"),
            surname: name("surname"),
        }))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_was_typed_stays_inside_its_quotes() {
        assert_eq!(clause(" Lena\n Fischer "), Some("Lena Fischer".to_owned()));
        assert_eq!(clause(r#"a" OR "b\"#), Some(r#"a\" OR \"b\\"#.to_owned()));
        assert_eq!(clause("R&D"), Some("R D".to_owned()));
        for empty in ["", " \u{202e}", "&"] {
            assert_eq!(clause(empty), None);
        }
        assert_eq!(clause(&"x".repeat(300)).unwrap().len(), MAX_QUERY_CHARS);
    }

    #[test]
    fn people_without_an_address_are_left_out() {
        let person = json!({"id": "1", "displayName": "Lena Fischer", "givenName": "Lena",
            "surname": null, "mail": "lena.fischer@example.com"});
        let person = parse_person(&person).unwrap().unwrap();
        assert_eq!(person.mailbox.address, "lena.fischer@example.com");
        assert_eq!(
            (person.given_name.as_str(), person.surname.as_str()),
            ("Lena", "")
        );
        assert_eq!(format!("{person:?}"), "DirectoryPerson { .. }");
        assert_eq!(
            parse_person(&json!({"displayName": "Printer", "mail": null})).unwrap(),
            None
        );
        assert!(parse_person(&json!("x")).is_err());
    }
}
