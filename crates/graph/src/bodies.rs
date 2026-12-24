//! A message opened for reading: its body, and what the reading pane needs that the list does not
//! have.
//!
//! `GET /me/messages/{id}` (<https://learn.microsoft.com/graph/api/message-get>, read
//! 2026-12-22). The body comes as HTML unless `Prefer: outlook.body-content-type="text"` asks for
//! text, also when it was written as plain text: Exchange converts it. Microsoft removes what it
//! holds for unsafe from that HTML (`outlook.allow-unsafe-html` would keep it and is never sent);
//! it stays untrusted all the same, and `crates/sanitize` decides what is shown.

use std::fmt;

use my_mail_model::Timestamp;
use reqwest::header::HeaderValue;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::Url;

use crate::client::{GraphClient, IMMUTABLE_IDS, unexpected};
use crate::error::GraphError;
use crate::folders::boolean;
use crate::messages::{self, Mailbox, MessageId};
use crate::pages::{parse_object, string, web_link};
use crate::tokens::AccessTokens;

/// What opening a message asks for (`$select`). The headers come only when named here; they are
/// asked for the message's own content type, the one trace of a mail written as plain text.
const BODY_SELECT: &str = "body,replyTo,bccRecipients,hasAttachments,webLink,\
lastModifiedDateTime,internetMessageHeaders";
/// `Prefer: outlook.body-content-type="text"`.
const AS_TEXT: HeaderValue = HeaderValue::from_static("outlook.body-content-type=\"text\"");

/// A message's body, as its writer or Exchange made it: untrusted, not sanitised.
///
/// `Debug` shows its kind and size only.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BodyContent {
    /// HTML, to be sanitised before anything shows it.
    Html(String),
    /// Plain text, to be shown as text.
    Text(String),
}

impl fmt::Debug for BodyContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kind, content) = match self {
            Self::Html(content) => ("Html", content),
            Self::Text(content) => ("Text", content),
        };
        write!(f, "{kind}({} bytes)", content.len())
    }
}

/// What the reading pane needs of a message besides its [`MessageRecord`](crate::MessageRecord).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageBody {
    /// The body.
    pub content: BodyContent,
    /// Where answers go, when the sender asked for another address than their own.
    pub reply_to: Vec<Mailbox>,
    /// The Bcc recipients: known only for mail the user sent or is writing.
    pub bcc: Vec<Mailbox>,
    /// Whether it has attachments besides inline ones. Microsoft leaves inline attachments out: a
    /// body that refers to parts by `cid:` has some even when this is `false`.
    pub has_attachments: bool,
    /// The message in Outlook on the web: the way to a file shared as a link, whose own address
    /// Microsoft Graph does not give.
    pub web_link: Option<Url>,
    /// When the message last changed, to know a kept body is still current.
    pub modified_at: Option<Timestamp>,
}

impl<T: AccessTokens> GraphClient<T> {
    /// Opens a message: its body and what comes with it; `None` when it does not exist (any more).
    ///
    /// A mail sent as plain text comes as [`BodyContent::Text`], in the words and lines of its
    /// writer: when the message's headers say it is `text/plain` and Graph answered with its own
    /// HTML of it, the text is asked for in a second request.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found".
    pub async fn message_body(&self, id: &MessageId) -> Result<Option<MessageBody>, GraphError> {
        let mut url = self.me(["messages", id.as_str()]);
        url.query_pairs_mut().append_pair("$select", BODY_SELECT);
        let Some(answer) = self.get_item(url, &[IMMUTABLE_IDS]).await? else {
            return Ok(None);
        };
        let opened = parse_object(&answer.bytes)
            .and_then(|message| parse_body(&message))
            .map_err(|problem| unexpected(answer.status, problem))?;
        let mut body = opened.body;
        if opened.written_as_text && matches!(body.content, BodyContent::Html(_)) {
            let mut url = self.me(["messages", id.as_str()]);
            url.query_pairs_mut().append_pair("$select", "body");
            let Some(answer) = self.get_item(url, &[IMMUTABLE_IDS, AS_TEXT]).await? else {
                return Ok(None);
            };
            body.content = parse_object(&answer.bytes)
                .and_then(|message| content(message.get("body")))
                .map_err(|problem| unexpected(answer.status, problem))?;
        }
        Ok(Some(body))
    }
}

/// A message answer, read.
pub(crate) struct OpenedMessage {
    pub(crate) body: MessageBody,
    /// Its headers say it was sent as `text/plain`.
    pub(crate) written_as_text: bool,
}

/// Reads a message resource for its body. Only the body itself must be there.
pub(crate) fn parse_body(message: &Value) -> Result<OpenedMessage, &'static str> {
    let object = message.as_object().ok_or("the message is not an object")?;
    let people = |name: &str| {
        object
            .get(name)
            .and_then(messages::recipients)
            .unwrap_or_default()
    };
    Ok(OpenedMessage {
        body: MessageBody {
            content: content(object.get("body"))?,
            reply_to: people("replyTo"),
            bcc: people("bccRecipients"),
            has_attachments: object
                .get("hasAttachments")
                .and_then(boolean)
                .unwrap_or(false),
            web_link: web_link(object.get("webLink")),
            modified_at: object.get("lastModifiedDateTime").and_then(messages::time),
        },
        written_as_text: is_plain_text(object),
    })
}

/// An `itemBody`. A null body or null content is an empty message; an unknown type is refused, as
/// neither showing it as text nor as HTML would be right.
pub(crate) fn content(body: Option<&Value>) -> Result<BodyContent, &'static str> {
    let object = match body {
        Some(Value::Object(object)) => object,
        Some(Value::Null) => return Ok(BodyContent::Text(String::new())),
        _ => return Err("the message has no body"),
    };
    let content = match object.get("content") {
        Some(Value::String(content)) => content.clone(),
        None | Some(Value::Null) => String::new(),
        Some(_) => return Err("the body of the message is not text"),
    };
    match string(object, "contentType") {
        Some(kind) if kind.eq_ignore_ascii_case("html") => Ok(BodyContent::Html(content)),
        Some(kind) if kind.eq_ignore_ascii_case("text") => Ok(BodyContent::Text(content)),
        _ => Err("the body of the message is of an unknown type"),
    }
}

/// Whether the message's `Content-Type` header (RFC 2045) is `text/plain`.
fn is_plain_text(message: &Map<String, Value>) -> bool {
    message
        .get("internetMessageHeaders")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .find(|header| {
            string(header, "name").is_some_and(|name| name.eq_ignore_ascii_case("content-type"))
        })
        .and_then(|header| string(header, "value"))
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("text/plain"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_body_is_html_or_text() {
        let read = |body: Value| content(Some(&body));
        assert_eq!(
            read(json!({"contentType": "html", "content": "<p>Hi</p>"})),
            Ok(BodyContent::Html("<p>Hi</p>".into()))
        );
        assert_eq!(
            read(json!({"contentType": "Text", "content": "Hi\r\n> there"})),
            Ok(BodyContent::Text("Hi\r\n> there".into()))
        );
        assert_eq!(
            read(json!({"contentType": "html", "content": null})),
            Ok(BodyContent::Html(String::new()))
        );
        assert_eq!(read(json!(null)), Ok(BodyContent::Text(String::new())));
        assert_eq!(read(json!("Hi")), Err("the message has no body"));
        assert_eq!(content(None), Err("the message has no body"));
        assert_eq!(
            read(json!({"contentType": "html", "content": 4})),
            Err("the body of the message is not text")
        );
        for unknown in [json!({"content": "Hi"}), json!({"contentType": "rtf"})] {
            assert_eq!(
                read(unknown),
                Err("the body of the message is of an unknown type")
            );
        }
    }

    #[test]
    fn plain_text_is_known_by_its_header() {
        let plain = |headers: Value| {
            is_plain_text(
                json!({"internetMessageHeaders": headers})
                    .as_object()
                    .unwrap(),
            )
        };
        assert!(plain(json!([
            {"name": "MIME-Version", "value": "1.0"},
            {"name": "content-type", "value": " Text/Plain ; charset=\"utf-8\""}
        ])));
        assert!(!plain(json!([
            {"name": "Content-Type", "value": "multipart/alternative; boundary=\"text/plain\""},
            {"name": "Content-Type", "value": "text/plain"}
        ])));
        for odd in [json!([]), json!(null), json!([1, {"name": "Content-Type"}])] {
            assert!(!plain(odd));
        }
    }

    #[test]
    fn everything_but_the_body_may_be_missing() {
        let bare = parse_body(&json!({"body": {"contentType": "text", "content": "x"}})).unwrap();
        assert!(!bare.written_as_text);
        assert_eq!(bare.body.reply_to, []);
        assert_eq!(bare.body.bcc, []);
        assert!(!bare.body.has_attachments);
        assert_eq!(bare.body.web_link, None);
        assert_eq!(bare.body.modified_at, None);
        assert!(parse_body(&json!([])).is_err());
        assert!(parse_body(&json!({})).is_err());
    }

    #[test]
    fn debug_shows_no_content() {
        let shown = format!(
            "{:?} {:?}",
            BodyContent::Html("secret".into()),
            BodyContent::Text("words".into())
        );
        assert_eq!(shown, "Html(6 bytes) Text(5 bytes)");
    }
}
