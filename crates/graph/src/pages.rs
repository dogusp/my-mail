//! Ordinary lists: pages of items joined by `@odata.nextLink` (delta rounds are in
//! [`delta`](crate::delta)), and what their items share.
//!
//! Microsoft (<https://learn.microsoft.com/graph/paging>): follow `@odata.nextLink` as it is until
//! an answer comes without one.

use std::collections::HashSet;

use reqwest::header::HeaderValue;
use serde_json::{Map, Value};
use url::Url;

use crate::client::{Call, GraphClient, Request, unexpected};
use crate::error::GraphError;
use crate::tokens::AccessTokens;

/// The most pages of one list read. A list here is a message's attachments or a few days of a
/// calendar, asked for a hundred at a time.
const MAX_PAGES: usize = 50;
/// The longest web address kept, in bytes. Teams' join links are a few hundred.
const MAX_LINK_BYTES: usize = 8 * 1024;

impl<T: AccessTokens> GraphClient<T> {
    /// Every item of the list at `url`, page after page, read with `parse`. Together they are at
    /// most `most`: a longer list is refused rather than cut, so nothing is missing unnoticed.
    pub(crate) async fn whole_list<I>(
        &self,
        url: Url,
        prefer: &[HeaderValue],
        most: usize,
        parse: fn(&Value) -> Result<I, &'static str>,
    ) -> Result<Vec<I>, GraphError> {
        let mut next = Some(url);
        let mut seen = HashSet::new();
        let mut items = Vec::new();
        while let Some(url) = next {
            if seen.len() == MAX_PAGES || !seen.insert(url.as_str().to_owned()) {
                return Err(GraphError::EndlessRound);
            }
            let body = self.get(url, Request::Plain, prefer).await?;
            let refused = |problem| unexpected(body.status, problem);
            let page = parse_list(&body.bytes).map_err(refused)?;
            if items.len() + page.items.len() > most {
                return Err(refused("the list is far longer than it can be"));
            }
            for item in &page.items {
                items.push(parse(item).map_err(refused)?);
            }
            next = page
                .next
                .map(|link| self.checked_answer_link(link))
                .transpose()?;
        }
        Ok(items)
    }
}

impl<T: AccessTokens> GraphClient<T> {
    /// The first `most` items of a list, and whether there are more. An empty page with a link to another says
    /// nothing yet ("even if the current response contains an empty result"), so it is read on until there are
    /// enough or the list is over. `ask` makes the request for each page.
    pub(crate) async fn first_items(
        &self,
        url: Url,
        most: usize,
        ask: impl Fn(Url) -> Call,
    ) -> Result<(Vec<Value>, bool), GraphError> {
        let mut next = Some(url);
        let mut seen = HashSet::new();
        let mut items = Vec::new();
        while let Some(url) = next {
            if seen.len() == MAX_PAGES || !seen.insert(url.as_str().to_owned()) {
                return Err(GraphError::EndlessRound);
            }
            let body = self.call(&ask(url)).await?;
            let mut page =
                parse_list(&body.bytes).map_err(|problem| unexpected(body.status, problem))?;
            items.append(&mut page.items);
            next = page
                .next
                .map(|link| self.checked_answer_link(link))
                .transpose()?;
            if items.len() >= most {
                let is_cut = next.is_some() || items.len() > most;
                items.truncate(most);
                return Ok((items, is_cut));
            }
        }
        Ok((items, false))
    }
}

/// One page of a list.
pub(crate) struct ListPage {
    pub(crate) items: Vec<Value>,
    pub(crate) next: Option<Url>,
}

/// Reads one page of a list: `value` (an array) and the link to the next page, if there is one.
pub(crate) fn parse_list(body: &[u8]) -> Result<ListPage, &'static str> {
    let Value::Object(mut object) =
        serde_json::from_slice(body).map_err(|_| "the answer is not JSON")?
    else {
        return Err("the answer is not a JSON object");
    };
    let next = match object.get("@odata.nextLink") {
        None | Some(Value::Null) => None,
        Some(Value::String(link)) => {
            Some(Url::parse(link).map_err(|_| "a link in the answer is not an address")?)
        }
        Some(_) => return Err("a link in the answer is not text"),
    };
    match object.remove("value") {
        Some(Value::Array(items)) => Ok(ListPage { items, next }),
        _ => Err("the answer has no list"),
    }
}

/// The JSON object in an answer.
pub(crate) fn parse_object(body: &[u8]) -> Result<Value, &'static str> {
    let value: Value = serde_json::from_slice(body).map_err(|_| "the answer is not JSON")?;
    if value.is_object() {
        Ok(value)
    } else {
        Err("the answer is not a JSON object")
    }
}

/// The text of a property; `None` when it is missing, null or not text.
pub(crate) fn string<'a>(object: &'a Map<String, Value>, name: &str) -> Option<&'a str> {
    object.get(name).and_then(Value::as_str)
}

/// A web address the user may be offered to open in the browser: `https` with a host and no
/// credentials, whoever wrote it. Anything else is not offered.
pub(crate) fn web_link(value: Option<&Value>) -> Option<Url> {
    let text = value?.as_str()?.trim();
    if text.len() > MAX_LINK_BYTES {
        return None;
    }
    Url::parse(text).ok().filter(|link| {
        link.scheme() == "https"
            && link.has_host()
            && link.username().is_empty()
            && link.password().is_none()
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_page_has_items_and_maybe_a_next_link() {
        let last = parse_list(br#"{"value":[{"id":"a"},{"id":"b"}]}"#).unwrap();
        assert_eq!(last.items.len(), 2);
        assert_eq!(last.next, None);
        let more = parse_list(br#"{"value":[],"@odata.nextLink":"https://g.example/x?$skip=10"}"#)
            .unwrap();
        assert_eq!(
            more.next.map(String::from).as_deref(),
            Some("https://g.example/x?$skip=10")
        );
        assert_eq!(
            parse_list(br#"{"value":[],"@odata.nextLink":null}"#)
                .unwrap()
                .next,
            None
        );
        for (body, problem) in [
            (&b"<html>"[..], "the answer is not JSON"),
            (b"[]", "the answer is not a JSON object"),
            (b"{}", "the answer has no list"),
            (br#"{"value":{}}"#, "the answer has no list"),
            (
                br#"{"value":[],"@odata.nextLink":"next"}"#,
                "a link in the answer is not an address",
            ),
            (
                br#"{"value":[],"@odata.nextLink":3}"#,
                "a link in the answer is not text",
            ),
        ] {
            assert_eq!(parse_list(body).err(), Some(problem));
        }
    }

    #[test]
    fn an_object_is_an_object() {
        assert_eq!(parse_object(b"{}"), Ok(json!({})));
        assert_eq!(parse_object(b"[1]"), Err("the answer is not a JSON object"));
        assert_eq!(parse_object(b"{"), Err("the answer is not JSON"));
    }

    #[test]
    fn only_plain_https_addresses_are_offered() {
        let link = |text: &str| web_link(Some(&json!(text))).map(String::from);
        assert_eq!(
            link(" https://teams.example.com/l/meetup?x=1 ").as_deref(),
            Some("https://teams.example.com/l/meetup?x=1")
        );
        for bad in [
            "",
            "http://teams.example.com/",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "https://bank.example@evil.example/",
            "https://:secret@evil.example/",
            "teams.example.com",
        ] {
            assert_eq!(link(bad), None, "{bad}");
        }
        assert_eq!(
            link(&format!("https://x.example/{}", "a".repeat(9000))),
            None
        );
        assert_eq!(web_link(Some(&json!(null))), None);
        assert_eq!(web_link(None), None);
    }
}
