//! Writing mail: drafts on the server, answers and forwards, and sending.
//!
//! A mail is always written as a draft and then sent (`POST /me/messages`, `PATCH`,
//! `POST /me/messages/{id}/send`), never in one request (`sendMail`): only a draft has an id, and
//! only the id tells later whether it was sent. Pages read 2026-12-22 (Microsoft's reference):
//! `user-post-messages`, `message-update`, `message-createreply`, `-createreplyall`,
//! `-createforward`, `message-send`, `singlevaluelegacyextendedproperty-get`, and the concept pages
//! "Overview of the send mail process" and "Obtain immutable identifiers".
//!
//! **Never twice.** A send whose answer is lost may have been done. The client does not send again;
//! it reports [`GraphError::OutcomeUnknown`], and [`GraphClient::settle_send`] finds out: with
//! immutable ids a sent draft keeps its id and stops being a draft ("this is the copy in Sent
//! Items"). Microsoft adds that this "might take time", so a message that is still a draft counts
//! as unsent only when it stays one for a while ([`SEND_PATIENCE`]).
//!
//! **Only what was just looked at.** `send` sends whatever the server has at that moment, moving a draft to
//! Deleted Items would move a message that was sent meanwhile, and writing a draft writes over what
//! another device wrote meanwhile. So the three rest on the caller's look, and the client never repeats them, not even after an answer that says "not
//! done": the caller looks again first.
//!
//! **Creating** a draft twice leaves an extra one in Drafts. So a new draft carries a key the app
//! chose ([`DraftKey`], a named property of the item that Outlook does not show): when the answer
//! is lost, the draft is looked up by it. An answer or a forward is made by the server from the
//! original; `createReply` is not documented to take such a property, so one whose answer is lost
//! ends as [`GraphError::OutcomeUnknown`]. Asking again is safe for the user: at worst an empty
//! answer stays in Drafts.

use std::fmt;
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::header::HeaderValue;
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::actions::importance_name;
use crate::bodies::{BodyContent, MessageBody, parse_body};
use crate::client::{Call, GraphClient, IMMUTABLE_IDS, Repeat, unexpected};
use crate::error::GraphError;
use crate::folders::{WellKnownFolder, boolean};
use crate::messages::{
    self, Importance, MESSAGE_SELECT, Mailbox, MessageChange, MessageId, MessageRecord,
};
use crate::organise::email_address;
use crate::retry;
use crate::text;
use crate::tokens::AccessTokens;

/// The most recipients (To, Cc and Bcc together) Exchange Online sends one message to, unless an
/// administrator set another limit: 500, the message resource says. For a warning while writing;
/// the server decides.
pub const USUAL_RECIPIENT_LIMIT: usize = 500;
/// How long [`GraphClient::settle_send`] should watch a message before "still a draft" is taken for
/// "not sent".
pub const SEND_PATIENCE: Duration = Duration::from_mins(2);

/// The longest pause between two looks at a message being sent.
const LONGEST_LOOK: Duration = Duration::from_secs(15);
/// How often a message is read until its two halves belong together.
const WHOLE_READS: u32 = 3;
/// How often a draft whose creation got no answer is looked up.
const KEY_LOOKUPS: u32 = 3;
/// The largest message [`GraphClient::create_whole`] is given: a request may have 4 MB (Microsoft's "Overview of the send mail process"),
/// and base64 makes four bytes of three.
pub const LARGEST_WHOLE: usize = 3 * 1024 * 1024 - 4096;

/// The named property a draft's key is kept in: a string in a property set of our own.
const KEY_PROPERTY: &str = "String {eb844b37-5fbd-4be0-bef1-afb9789eebe5} Name my-mail-draft-key";
/// The longest `internetMessageId` kept (RFC 5322 lines have at most 998 characters).
const MAX_INTERNET_ID_LEN: usize = 998;
/// `Prefer: outlook.body-content-type="html"`: the quoted original comes as HTML.
const HTML_BODY: HeaderValue = HeaderValue::from_static("outlook.body-content-type=\"html\"");
/// `Prefer: return=minimal`.
const MINIMAL: HeaderValue = HeaderValue::from_static("return=minimal");

/// What a user wrote. `Debug` shows sizes only.
#[derive(Clone, PartialEq, Eq)]
pub struct Draft {
    /// The subject.
    pub subject: String,
    /// The body. Inline pictures are `cid:` references to attachments with that content id.
    pub body: BodyContent,
    /// The To recipients.
    pub to: Vec<Mailbox>,
    /// The Cc recipients.
    pub cc: Vec<Mailbox>,
    /// The Bcc recipients.
    pub bcc: Vec<Mailbox>,
    /// Where answers should go, when not to the sender.
    pub reply_to: Vec<Mailbox>,
    /// The importance.
    pub importance: Importance,
    /// Ask the recipients' programs to say when it was read.
    pub read_receipt: bool,
}

impl fmt::Debug for Draft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Draft")
            .field("body", &self.body)
            .field("to", &self.to.len())
            .field("cc", &self.cc.len())
            .field("bcc", &self.bcc.len())
            .field("reply_to", &self.reply_to.len())
            .field("importance", &self.importance)
            .field("read_receipt", &self.read_receipt)
            .finish_non_exhaustive()
    }
}

impl Draft {
    fn to_json(&self) -> Result<Value, GraphError> {
        let people = |people: &[Mailbox]| -> Result<Value, GraphError> {
            people
                .iter()
                .map(|person| Ok(json!({ "emailAddress": email_address(person)? })))
                .collect::<Result<Vec<_>, GraphError>>()
                .map(Value::Array)
        };
        let (kind, content) = match &self.body {
            BodyContent::Html(content) => ("html", content),
            BodyContent::Text(content) => ("text", content),
        };
        Ok(json!({
            "subject": text::one_line(&self.subject, usize::MAX / 8),
            "body": { "contentType": kind, "content": content },
            "toRecipients": people(&self.to)?,
            "ccRecipients": people(&self.cc)?,
            "bccRecipients": people(&self.bcc)?,
            "replyTo": people(&self.reply_to)?,
            "importance": importance_name(self.importance),
            "isReadReceiptRequested": self.read_receipt,
        }))
    }
}

/// The key a draft made by the app is found by when the answer to its creation was lost. The app
/// keeps it before it asks for the draft.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DraftKey(String);

impl DraftKey {
    /// A new key from random bytes.
    #[must_use]
    pub fn new(random: [u8; 16]) -> Self {
        use fmt::Write as _;
        Self(random.iter().fold(String::new(), |mut key, byte| {
            let _ = write!(key, "{byte:02x}");
            key
        }))
    }

    /// A key kept earlier: 32 hexadecimal digits.
    #[must_use]
    pub fn from_stored(key: &str) -> Option<Self> {
        (key.len() == 32 && key.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .then(|| Self(key.to_ascii_lowercase()))
    }

    /// The key as text, to keep it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A draft as the server has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedDraft {
    /// The message, with the id it keeps when it is sent. One found by its key may have been sent
    /// already: then [`MessageRecord::is_draft`] is `false`. A new draft comes without From and
    /// Sender ([`MessageRecord::fields`]), so it is not a whole record; the next delta brings one.
    pub message: MessageRecord,
    /// Its body (for an answer or a forward, the quoted original: untrusted HTML), Bcc and
    /// Reply-To.
    pub body: MessageBody,
    /// Its `Message-ID`.
    pub internet_message_id: Option<String>,
    /// Whether it was looked up ([`GraphClient::find_draft`]) rather than told by the request that wrote
    /// it: then it says how the draft is now, which somebody may have changed since.
    pub is_looked_up: bool,
}

/// How a message is answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerKind {
    /// To its sender (or where the sender asked answers to go).
    Reply,
    /// To its sender and every recipient.
    ReplyAll,
    /// On to somebody else, with its attachments.
    Forward,
}

/// What became of a message that was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendState {
    /// Sent: it is no draft any more.
    Sent,
    /// Still a draft: not sent, or still on its way out.
    StillDraft,
    /// Not in the mailbox (at the moment): on its way out, or sent and deleted since. Never a
    /// reason to send it again.
    Gone,
}

impl<T: AccessTokens> GraphClient<T> {
    /// Creates a draft in the Drafts folder.
    ///
    /// When the answer is lost, the draft is looked up by its key before anything is reported.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]. [`GraphError::OutcomeUnknown`]: ask [`GraphClient::find_draft`] with
    /// the same key later, and create it again only when that finds nothing.
    pub async fn create_draft(
        &self,
        key: &DraftKey,
        draft: &Draft,
    ) -> Result<SavedDraft, GraphError> {
        let mut body = draft.to_json()?;
        body["singleValueExtendedProperties"] =
            json!([{ "id": KEY_PROPERTY, "value": key.as_str() }]);
        let call = Call::post(self.me(["messages"]), Repeat::Never)
            .prefer(IMMUTABLE_IDS)
            .json(&body);
        let unknown = match self.answer(&call, parse_saved).await {
            Err(error @ GraphError::OutcomeUnknown(_)) => error,
            answer => return answer,
        };
        for attempt in 0..KEY_LOOKUPS {
            tokio::time::sleep(retry::backoff(&self.inner.config.retry, attempt)).await;
            match self.find_draft(key).await {
                Ok(Some(found)) => return Ok(found),
                Ok(None) => {}
                Err(error) => {
                    tracing::debug!(%error, "a draft could not be looked up");
                    break;
                }
            }
        }
        Err(unknown)
    }

    /// The message made with `key`, wherever it is now, if there is one. `None` only when Microsoft's list of such
    /// messages was read to its end.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn find_draft(&self, key: &DraftKey) -> Result<Option<SavedDraft>, GraphError> {
        let mut url = self.me(["messages"]);
        url.query_pairs_mut()
            .append_pair("$select", &saved_select())
            .append_pair(
                "$filter",
                &format!(
                    "singleValueExtendedProperties/Any(ep: ep/id eq '{KEY_PROPERTY}' \
                     and ep/value eq '{}')",
                    key.as_str()
                ),
            );
        // An empty page with a link to another is no answer yet: taken for one, the mail would be made twice.
        let ask = |url| Call::get(url).prefer(IMMUTABLE_IDS);
        let (found, _) = self.first_items(url, 1, ask).await?;
        found
            .first()
            .map(|item| parse_saved(item).map_err(|problem| unexpected(200, problem)))
            .transpose()
            .map(|found| {
                found.map(|found| SavedDraft {
                    is_looked_up: true,
                    ..found
                })
            })
    }

    /// Creates a draft from a whole message, just as it is to travel (`POST /me/messages` with MIME content,
    /// <https://learn.microsoft.com/graph/api/user-post-messages>): what is encrypted or signed goes no other way. It gives the id the
    /// message keeps when it is sent.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]. [`GraphError::OutcomeUnknown`]: ask [`GraphClient::find_whole`] before it is created again.
    pub async fn create_whole(&self, message: &[u8]) -> Result<MessageId, GraphError> {
        if message.len() > LARGEST_WHOLE {
            return Err(GraphError::AttachmentTooLarge {
                size: message.len() as u64,
                limit: LARGEST_WHOLE as u64,
            });
        }
        let call = Call::post(self.me(["messages"]), Repeat::Never)
            .prefer(IMMUTABLE_IDS)
            .mime(message);
        self.answer(&call, message_id).await
    }

    /// The message with this `Message-ID`, given without its brackets, wherever it is now: a draft, or sent.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn find_whole(&self, internet_id: &str) -> Result<Option<MessageId>, GraphError> {
        let mut url = self.me(["messages"]);
        let quoted = internet_id.replace('\'', "''");
        url.query_pairs_mut()
            .append_pair("$select", "id")
            .append_pair("$filter", &format!("internetMessageId eq '<{quoted}>'"));
        let ask = |url| Call::get(url).prefer(IMMUTABLE_IDS);
        let (found, _) = self.first_items(url, 1, ask).await?;
        let found = found.first().map(|item| message_id(item));
        found
            .transpose()
            .map_err(|problem| unexpected(200, problem))
    }

    /// Creates the draft of an answer to a message, or of forwarding it: with the recipients, the
    /// subject, the quoted original and (forwarding) the attachments Exchange gives it.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; after [`GraphError::OutcomeUnknown`] it may be asked for again, at the
    /// price of an extra draft.
    pub async fn create_answer(
        &self,
        to: &MessageId,
        answer: AnswerKind,
    ) -> Result<SavedDraft, GraphError> {
        let verb = match answer {
            AnswerKind::Reply => "createReply",
            AnswerKind::ReplyAll => "createReplyAll",
            AnswerKind::Forward => "createForward",
        };
        let call = Call::post(self.me(["messages", to.as_str(), verb]), Repeat::Never)
            .prefer(IMMUTABLE_IDS)
            .prefer(HTML_BODY);
        self.answer(&call, parse_saved).await
    }

    /// Writes everything of a draft over what the server has. The last writer wins: Graph
    /// documents no way to say "only if nobody changed it". So the caller compares the draft right before,
    /// and this sends the request once: turned away or in doubt, it is compared again before the next one.
    ///
    /// Returns the draft as this request left it, which a look afterwards does not tell: somebody may
    /// have changed it in between. `None` when it was written and the answer does not say how it
    /// is.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; [`GraphError::NotFound`] when the draft was deleted elsewhere. After an
    /// error that is no refusal it may have been written.
    pub async fn update_draft(
        &self,
        id: &MessageId,
        draft: &Draft,
    ) -> Result<Option<SavedDraft>, GraphError> {
        let call = Call::patch(self.me(["messages", id.as_str()]), Repeat::Checked)
            .prefer(IMMUTABLE_IDS)
            .prefer(HTML_BODY)
            .json(&draft.to_json()?);
        match self.answer(&call, parse_saved).await {
            Ok(saved) => Ok(Some(saved)),
            // Only an answer that says "done" is read at all.
            Err(GraphError::UnexpectedResponse { status, problem }) => {
                tracing::debug!(
                    status,
                    problem,
                    "a draft was written, and not told how it is"
                );
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// Throws a draft away: it goes to Deleted Items, from where it can be taken back. One that
    /// is gone already is no error. Ask [`GraphClient::send_state`] right before: one that was sent
    /// would be taken out of Sent Items.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found". It is asked for once; look again before asking again.
    pub async fn discard_draft(&self, id: &MessageId) -> Result<(), GraphError> {
        let call = Call::post(self.me(["messages", id.as_str(), "move"]), Repeat::Checked)
            .prefer(IMMUTABLE_IDS)
            .prefer(MINIMAL)
            .json(&json!({ "destinationId": WellKnownFolder::DeletedItems.graph_name() }));
        self.gone(&call).await
    }

    /// Deletes a draft for good: nobody finds it in Deleted Items. For what must not stay there readable. One that is gone already is no
    /// error. Ask [`GraphClient::send_state`] right before, as for [`GraphClient::discard_draft`].
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found". It is asked for once; look again before asking again.
    pub async fn erase_draft(&self, id: &MessageId) -> Result<(), GraphError> {
        let url = self.me(["messages", id.as_str(), "permanentDelete"]);
        let call = Call::post(url, Repeat::Checked).prefer(IMMUTABLE_IDS);
        self.gone(&call).await
    }

    /// Sends a draft, with whatever the server has of it at that moment. It is sent once or not at all:
    /// this never repeats the request. After an answer that it was turned away (throttled, a refused
    /// token) the caller compares the draft again before it asks again, since the wait may have been
    /// long.
    ///
    /// It leaves by `latest` or not at all ([`GraphError::CheckAgain`]): [`CHECK_HOLDS`](crate::CHECK_HOLDS) after
    /// the draft was compared. Compare and send it with a client that has all it needs
    /// ([`GraphClient::in_hand`]), so that nothing holds it up in between.
    ///
    /// Success means Microsoft took it ("202 Accepted"); a message that cannot be delivered comes
    /// back to the Inbox as a report. Dropping the future while it runs leaves the outcome as
    /// unknown as a lost answer does.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]. After [`GraphError::OutcomeUnknown`], ask
    /// [`GraphClient::settle_send`] before anything else. Every other error means it was not sent.
    pub async fn send_draft(&self, id: &MessageId, latest: Instant) -> Result<(), GraphError> {
        let call = Call::post(self.me(["messages", id.as_str(), "send"]), Repeat::Checked)
            .leaves_by(latest)
            .prefer(IMMUTABLE_IDS);
        self.done(&call).await.map_err(in_doubt)
    }

    /// Where a message that was sent is at this moment.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found".
    pub async fn send_state(&self, id: &MessageId) -> Result<SendState, GraphError> {
        let mut url = self.me(["messages", id.as_str()]);
        url.query_pairs_mut().append_pair("$select", "isDraft");
        let Some(body) = self.get_item(url, &[IMMUTABLE_IDS]).await? else {
            return Ok(SendState::Gone);
        };
        match body.json()?.get("isDraft").and_then(boolean) {
            Some(true) => Ok(SendState::StillDraft),
            Some(false) => Ok(SendState::Sent),
            None => Err(unexpected(
                body.status,
                "the answer does not say whether the message is a draft",
            )),
        }
    }

    /// A message with its text and all it is addressed to, as it was at one moment; `None` when it is gone.
    ///
    /// They are two requests, and another device may change it in between. Then the two do not belong together: a
    /// new recipient would be missing from what looks like the newest text, and be written over. So both are
    /// asked for again until they are of the same date.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; [`GraphError::CheckAgain`] when it is changed faster than it can be read.
    pub async fn whole_message(
        &self,
        id: &MessageId,
    ) -> Result<Option<(MessageRecord, MessageBody)>, GraphError> {
        for _ in 0..WHOLE_READS {
            let read = tokio::try_join!(self.fetch_message(id), self.message_body(id))?;
            let (Some(record), Some(body)) = read else {
                return Ok(None);
            };
            if record.modified_at == body.modified_at {
                return Ok(Some((record, body)));
            }
        }
        Err(GraphError::CheckAgain)
    }

    /// Finds out whether a message whose send got no answer was sent: watches it until it is, or
    /// until `patience` is over ([`SEND_PATIENCE`]).
    ///
    /// [`SendState::StillDraft`] is then as good a "not sent" as Microsoft gives, and the message
    /// may be sent again; [`SendState::Gone`] never is.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found"; nothing is known then, and it is asked again later.
    pub async fn settle_send(
        &self,
        id: &MessageId,
        patience: Duration,
    ) -> Result<SendState, GraphError> {
        let until = Instant::now() + patience;
        let mut pause = self.inner.config.retry.base_delay.min(LONGEST_LOOK);
        loop {
            let state = self.send_state(id).await?;
            let left = until.saturating_duration_since(Instant::now());
            if state == SendState::Sent || left.is_zero() {
                return Ok(state);
            }
            tokio::time::sleep(pause.min(left)).await;
            pause = (pause * 2).min(LONGEST_LOOK);
        }
    }
}

/// What a request that must not be done twice and is asked for once ended with: an outcome nobody knows when
/// it may have been done.
pub(crate) fn in_doubt(error: GraphError) -> GraphError {
    if may_be_done(&error) {
        GraphError::unknown(error)
    } else {
        error
    }
}

/// Whether a request that ended with `error` may have been done all the same: it reached the server, and
/// no answer says that it was turned away.
fn may_be_done(error: &GraphError) -> bool {
    if let Some(answer) = error.service_error() {
        return StatusCode::from_u16(answer.status()).map_or(true, retry::leaves_open);
    }
    // No connection was made, or nothing was sent at all, in every other case.
    matches!(
        error,
        GraphError::Network(_)
            | GraphError::Timeout(_)
            | GraphError::Stalled
            | GraphError::Decode(_)
            | GraphError::UnexpectedResponse { .. }
    )
}

fn message_id(message: &Value) -> Result<MessageId, &'static str> {
    let id = message.get("id").and_then(Value::as_str);
    id.and_then(MessageId::from_stored)
        .ok_or("a message without an id")
}

/// `$select` of a [`SavedDraft`].
fn saved_select() -> String {
    format!("{MESSAGE_SELECT},body,bccRecipients,replyTo,webLink,internetMessageId")
}

/// A draft in an answer.
pub(crate) fn parse_saved(message: &Value) -> Result<SavedDraft, &'static str> {
    let MessageChange::Upsert(record) = messages::parse_message(message)? else {
        return Err("the message in the answer is a removed one");
    };
    Ok(SavedDraft {
        message: *record,
        body: parse_body(message)?.body,
        internet_message_id: message
            .get("internetMessageId")
            .and_then(Value::as_str)
            .and_then(|id| text::identifier(id.trim(), MAX_INTERNET_ID_LEN)),
        is_looked_up: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(name: &str, address: &str) -> Mailbox {
        Mailbox {
            name: name.into(),
            address: address.into(),
        }
    }

    fn draft() -> Draft {
        Draft {
            subject: "Lunch\r\nBcc: x@example.com".into(),
            body: BodyContent::Html("<p>One?</p>".into()),
            to: vec![person("Alex", "alex@example.com")],
            cc: vec![person("", "sam@example.com")],
            bcc: vec![],
            reply_to: vec![],
            importance: Importance::High,
            read_receipt: true,
        }
    }

    #[test]
    fn a_draft_is_a_message_resource() {
        assert_eq!(
            draft().to_json().unwrap(),
            json!({
                "subject": "Lunch Bcc: x@example.com",
                "body": {"contentType": "html", "content": "<p>One?</p>"},
                "toRecipients": [{"emailAddress": {"address": "alex@example.com", "name": "Alex"}}],
                "ccRecipients": [{"emailAddress": {"address": "sam@example.com"}}],
                "bccRecipients": [],
                "replyTo": [],
                "importance": "high",
                "isReadReceiptRequested": true
            })
        );
        let mut text = draft();
        text.body = BodyContent::Text("One?\n".into());
        assert_eq!(
            text.to_json().unwrap()["body"],
            json!({"contentType": "text", "content": "One?\n"})
        );
        text.bcc = vec![person("Nobody", " ")];
        assert!(matches!(text.to_json(), Err(GraphError::InvalidInput(_))));
        let shown = format!("{:?}", draft());
        assert!(!shown.contains("Lunch") && !shown.contains("alex") && !shown.contains("One"));
    }

    #[test]
    fn keys_are_kept_as_text() {
        let key = DraftKey::new([0xab; 16]);
        assert_eq!(key.as_str(), "ab".repeat(16));
        assert_eq!(DraftKey::from_stored(&"AB".repeat(16)), Some(key));
        for bad in [
            "",
            "ab",
            &"zz".repeat(16),
            "' or '1' eq '1' or 'aaaaaaaaaaaa",
        ] {
            assert_eq!(DraftKey::from_stored(bad), None);
        }
    }

    #[test]
    fn a_saved_draft_needs_an_id_and_a_body() {
        let body = json!({"contentType": "html", "content": "<p>Quote</p>"});
        let saved = parse_saved(&json!({
            "id": "m-1", "isDraft": true, "body": body,
            "internetMessageId": " <a@example.com> "
        }))
        .unwrap();
        assert!(saved.message.is_draft);
        assert_eq!(
            saved.internet_message_id.as_deref(),
            Some("<a@example.com>")
        );
        assert!(!format!("{saved:?}").contains("Quote"));
        for bad in [
            json!({"body": body}),
            json!({"id": "m-1"}),
            json!({"id": "m-1", "@removed": {"reason": "deleted"}, "body": body}),
        ] {
            assert!(parse_saved(&bad).is_err(), "{bad}");
        }
    }
}
