//! Searching the mailbox on the server: `GET /me/messages?$search=…`, or in one folder
//! `GET /me/mailFolders/{id}/messages?$search=…`.
//!
//! Microsoft (<https://learn.microsoft.com/graph/search-query-parameter>, read on 2026-12-22):
//!
//! - "You can currently search only message and person collections. A $search request returns up to
//!   1,000 results." What is beyond is not to be had, also not page by page.
//! - "If you do a search on messages […] the results are sorted by date and time that the messages
//!   were sent"; `$search` cannot be combined with `$filter` or `$orderby` on messages.
//! - The value is a KQL expression in double quotes. It is written by the caller (my-mail-search's
//!   `Kql`), which knows what was asked for; here it is only encoded for the address.

use std::collections::HashSet;

use serde_json::Value;

use crate::client::{GraphClient, IMMUTABLE_IDS, Request, unexpected};
use crate::error::GraphError;
use crate::folders::FolderId;
use crate::messages::{MESSAGE_SELECT, MessageChange, MessageRecord, parse_message};
use crate::pages::parse_list;
use crate::tokens::AccessTokens;

/// The most messages a search returns, whatever there is.
pub const MAX_SEARCH_RESULTS: usize = 1_000;

/// How many messages a page is asked to hold.
const PAGE_SIZE: &str = "100";

/// The most pages read of one search: Graph may send smaller ones than it was asked for.
const MAX_PAGES: usize = 100;

/// What the server found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ServerFound {
    /// The messages, those sent last first.
    pub messages: Vec<MessageRecord>,
    /// There may be more than the server gives ([`MAX_SEARCH_RESULTS`]).
    pub cut: bool,
}

impl<T: AccessTokens> GraphClient<T> {
    /// Searches the mailbox, or one of its folders, for `search`: the value of `$search`, a KQL
    /// expression in double quotes. The messages come with the list's fields and immutable ids.
    ///
    /// A message that cannot be read is left out, so that it does not hide the others.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; [`ErrorKind::NotFound`](crate::ErrorKind::NotFound) when the folder is
    /// gone.
    pub async fn search_messages(
        &self,
        search: &str,
        folder: Option<&FolderId>,
    ) -> Result<ServerFound, GraphError> {
        let mut url = match folder {
            Some(folder) => self.me(["mailFolders", folder.as_str(), "messages"]),
            None => self.me(["messages"]),
        };
        url.query_pairs_mut()
            .append_pair("$search", search)
            .append_pair("$select", MESSAGE_SELECT)
            .append_pair("$top", PAGE_SIZE);
        let mut next = Some(url);
        let mut pages = HashSet::new();
        let mut known = HashSet::new();
        let mut found = ServerFound::default();
        let mut unreadable = 0_usize;
        while let Some(url) = next {
            if pages.len() == MAX_PAGES || !pages.insert(url.as_str().to_owned()) {
                return Err(GraphError::EndlessRound);
            }
            let body = self.get(url, Request::Plain, &[IMMUTABLE_IDS]).await?;
            let page =
                parse_list(&body.bytes).map_err(|problem| unexpected(body.status, problem))?;
            next = page
                .next
                .map(|link| self.checked_answer_link(link))
                .transpose()?;
            for item in &page.items {
                match read(item) {
                    // Mail that comes while the pages are read moves the later ones along.
                    Some(message) if known.insert(message.id.clone()) => {
                        found.messages.push(message);
                    }
                    Some(_) => {}
                    None => unreadable += 1,
                }
            }
            if found.messages.len() >= MAX_SEARCH_RESULTS {
                found.messages.truncate(MAX_SEARCH_RESULTS);
                found.cut = true;
                break;
            }
        }
        if unreadable > 0 {
            tracing::warn!(
                unreadable,
                "messages that were found make no sense and are left out"
            );
        }
        Ok(found)
    }
}

fn read(item: &Value) -> Option<MessageRecord> {
    match parse_message(item) {
        Ok(MessageChange::Upsert(record)) => Some(*record),
        Ok(MessageChange::Removed { .. }) | Err(_) => None,
    }
}
