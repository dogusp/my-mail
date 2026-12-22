//! What a user does to messages: read, flag, categorise, move, delete, junk; one or thousands at
//! once.
//!
//! Every action goes through [`batch`](crate::batch): a click on one message is a batch of one, so
//! there is one path with one set of rules. The pages behind it, read 2026-12-22:
//! `message-update`, `followupflag`, `message-move`, `message-copy`, `message-permanentdelete` and
//! `inferenceclassificationoverride` in Microsoft's reference.
//!
//! **Junk** is a move to Junk Email, and not junk a move to the Inbox. Graph's `reportMessage` would
//! also tell Microsoft about the message, which the user did not ask for.
//!
//! **Deleting** is a move to Deleted Items. `DELETE /me/messages/{id}` exists, but its page does
//! not say where the message goes, and a delete the user cannot take back is not a guess to make.
//! Deleting for good is `permanentDelete`, and only that.
//!
//! **Doing it twice.** Everything here sets a state (read, flagged, in that folder, gone) and may
//! be repeated, except copying, which makes a second copy: a copy whose answer is lost is
//! reported as [`GraphError::OutcomeUnknown`] and never sent again by the client.

use std::collections::HashSet;

use my_mail_model::Timestamp;
use serde_json::{Value, json};

use crate::batch::{Part, PartOutcome};
use crate::client::{GraphClient, IMMUTABLE_IDS, Repeat, Request, unexpected};
use crate::error::{ErrorKind, GraphError};
use crate::folders::{FolderId, WellKnownFolder};
use crate::messages::{Importance, Inference, MessageId};
use crate::pages::parse_list;
use crate::text;
use crate::tokens::AccessTokens;
use crate::wall_time::WallTime;

/// The longest category name sent, in characters (Outlook's limit).
pub(crate) const MAX_CATEGORY_CHARS: usize = 255;
/// How many unread messages one page of "mark all as read" asks for (Graph's largest page).
const UNREAD_PAGE: &str = "1000";
/// How many pages of unread messages are read before those are marked and the rest is asked for.
const UNREAD_PAGES: usize = 20;

/// `Prefer` for an action whose answer nobody reads: ids that stay when a message moves, and no
/// message sent back where Graph can leave it out (its best practices, "Getting minimal
/// responses").
const QUIET: &str = "IdType=\"ImmutableId\", return=minimal";
/// `Prefer` for a copy: its answer has the new message's id.
const WITH_ID: &str = "IdType=\"ImmutableId\"";

/// A folder as a destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    /// A folder by its id.
    Folder(FolderId),
    /// A folder by its well-known name, in whatever language the mailbox is.
    WellKnown(WellKnownFolder),
}

impl Destination {
    pub(crate) fn as_str(&self) -> &str {
        match self {
            Self::Folder(id) => id.as_str(),
            Self::WellKnown(folder) => folder.graph_name(),
        }
    }
}

impl From<FolderId> for Destination {
    fn from(id: FolderId) -> Self {
        Self::Folder(id)
    }
}

impl From<WellKnownFolder> for Destination {
    fn from(folder: WellKnownFolder) -> Self {
        Self::WellKnown(folder)
    }
}

/// A follow-up flag to set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlagChange {
    /// No flag; its dates go with it.
    Clear,
    /// Flagged, without dates. A flag that has dates keeps them: clear it first to be rid of them.
    Flag,
    /// Flagged, to be done between two days. Microsoft refuses a due date without a start date.
    FlagUntil {
        /// When to begin.
        start: WallTime,
        /// When it is due.
        due: WallTime,
    },
    /// Done.
    Complete,
}

impl FlagChange {
    fn to_json(&self) -> Value {
        match self {
            Self::Clear => json!({ "flagStatus": "notFlagged" }),
            Self::Flag => json!({ "flagStatus": "flagged" }),
            Self::FlagUntil { start, due } => json!({
                "flagStatus": "flagged",
                "startDateTime": start.to_json(),
                "dueDateTime": due.to_json(),
            }),
            Self::Complete => json!({ "flagStatus": "complete" }),
        }
    }
}

/// One thing done to one message.
///
/// `Debug` does not show category names.
#[derive(Clone, PartialEq, Eq)]
pub enum MessageAction {
    /// Marks it read or unread.
    SetRead(bool),
    /// Sets or clears its flag.
    SetFlag(FlagChange),
    /// Sets its importance.
    SetImportance(Importance),
    /// Replaces its categories, by name. A name that is not in the mailbox's list shows without a
    /// colour.
    SetCategories(Vec<String>),
    /// Puts this one message under Focused or Other ("a one-off designation"); for a sender's
    /// future mail, see [`GraphClient::set_sender_inference`].
    SetInference(Inference),
    /// Moves it. It keeps its id.
    Move(Destination),
    /// Copies it; the copy has an id of its own.
    Copy(Destination),
    /// Deletes it for good. Nothing the user has brings it back.
    DeleteForever,
}

impl std::fmt::Debug for MessageAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SetRead(read) => write!(f, "SetRead({read})"),
            Self::SetFlag(flag) => write!(f, "SetFlag({flag:?})"),
            Self::SetImportance(importance) => write!(f, "SetImportance({importance:?})"),
            Self::SetCategories(names) => write!(f, "SetCategories({} names)", names.len()),
            Self::SetInference(inference) => write!(f, "SetInference({inference:?})"),
            Self::Move(to) => write!(f, "Move({to:?})"),
            Self::Copy(to) => write!(f, "Copy({to:?})"),
            Self::DeleteForever => f.write_str("DeleteForever"),
        }
    }
}

impl MessageAction {
    /// To Deleted Items, where it can be taken back from.
    #[must_use]
    pub fn delete() -> Self {
        Self::Move(WellKnownFolder::DeletedItems.into())
    }

    /// To the Archive folder.
    #[must_use]
    pub fn archive() -> Self {
        Self::Move(WellKnownFolder::Archive.into())
    }

    /// To Junk Email. Only a move: nothing is reported to Microsoft.
    #[must_use]
    pub fn junk() -> Self {
        Self::Move(WellKnownFolder::JunkEmail.into())
    }

    /// Back from Junk Email to the Inbox. Only a move, too.
    #[must_use]
    pub fn not_junk() -> Self {
        Self::Move(WellKnownFolder::Inbox.into())
    }

    /// The method, what follows the message's address, the body, and whether it may be repeated.
    fn request(&self) -> (&'static str, Option<&'static str>, Option<Value>, Repeat) {
        let patch = |body: Value| ("PATCH", None, Some(body), Repeat::Harmless);
        match self {
            Self::SetRead(read) => patch(json!({ "isRead": read })),
            Self::SetFlag(flag) => patch(json!({ "flag": flag.to_json() })),
            Self::SetImportance(importance) => {
                patch(json!({ "importance": importance_name(*importance) }))
            }
            Self::SetCategories(names) => patch(json!({ "categories": names })),
            Self::SetInference(inference) => {
                patch(json!({ "inferenceClassification": inference_name(*inference) }))
            }
            Self::Move(to) => (
                "POST",
                Some("move"),
                Some(json!({ "destinationId": to.as_str() })),
                Repeat::Harmless,
            ),
            Self::Copy(to) => (
                "POST",
                Some("copy"),
                Some(json!({ "destinationId": to.as_str() })),
                Repeat::Never,
            ),
            Self::DeleteForever => ("POST", Some("permanentDelete"), None, Repeat::Harmless),
        }
    }

    /// Whether Graph can be asked for it at all.
    fn check(&self) -> Result<(), GraphError> {
        match self {
            Self::SetCategories(names) => names.iter().try_for_each(|name| check_category(name)),
            _ => Ok(()),
        }
    }
}

/// `importance` as Graph writes it.
pub(crate) fn importance_name(importance: Importance) -> &'static str {
    match importance {
        Importance::Low => "low",
        Importance::Normal => "normal",
        Importance::High => "high",
    }
}

/// `inferenceClassification` as Graph writes it.
pub(crate) fn inference_name(inference: Inference) -> &'static str {
    match inference {
        Inference::Focused => "focused",
        Inference::Other => "other",
    }
}

/// A category's name: something, on one line, and not longer than Outlook's.
pub(crate) fn check_category(name: &str) -> Result<(), GraphError> {
    if name.trim().is_empty() {
        Err(GraphError::InvalidInput("a category needs a name"))
    } else if name.chars().count() > MAX_CATEGORY_CHARS {
        Err(GraphError::InvalidInput("the category's name is too long"))
    } else if name.chars().any(char::is_control) {
        Err(GraphError::InvalidInput(
            "the category's name has a line break or another control character",
        ))
    } else {
        Ok(())
    }
}

/// What became of one action.
#[derive(Debug)]
#[non_exhaustive]
pub enum ActionOutcome {
    /// Done.
    Done,
    /// Copied; the copy's id, when the answer had one.
    Copied(Option<MessageId>),
    /// Not done: this message was refused (it is gone, …), or
    /// [`ErrorKind::OutcomeUnknown`](crate::ErrorKind::OutcomeUnknown) for a copy that may exist.
    Failed(GraphError),
    /// Not known to have been done, because the run was stopped
    /// ([`ActionReport::stopped`]). Asking again is harmless.
    Pending,
    /// Not tried, because an action before it on the same message failed or may have. What was
    /// to follow it may be wrong without it (copy, then delete for good): ask the user again.
    Skipped,
}

/// What became of a list of actions.
#[derive(Debug)]
pub struct ActionReport {
    /// One outcome for each action, in their order.
    pub outcomes: Vec<ActionOutcome>,
    /// What ended the run before its end: no connection, a throttling longer than the client sits
    /// through ([`GraphError::retry_after`] says how long), an account that must sign in again.
    pub stopped: Option<GraphError>,
}

impl ActionReport {
    /// Whether every action was done.
    #[must_use]
    pub fn all_done(&self) -> bool {
        self.outcomes
            .iter()
            .all(|outcome| matches!(outcome, ActionOutcome::Done | ActionOutcome::Copied(_)))
    }
}

/// What "mark all as read" did.
#[derive(Debug)]
pub struct MarkedRead {
    /// The messages marked read.
    pub read: Vec<MessageId>,
    /// The messages that could not be.
    pub failed: Vec<(MessageId, GraphError)>,
    /// What ended it before every unread message was asked for. Asking again goes on from there.
    pub stopped: Option<GraphError>,
}

impl<T: AccessTokens> GraphClient<T> {
    /// Does each action to its message, twenty per request, and says what became of each.
    ///
    /// Actions on the same message are done in the order given, and end with the first that is not
    /// done ([`ActionOutcome::Skipped`]); others in any order. A message that is gone already
    /// counts as deleted.
    pub async fn act(&self, work: &[(MessageId, MessageAction)]) -> ActionReport {
        let mut outcomes: Vec<ActionOutcome> = Vec::with_capacity(work.len());
        let mut parts = Vec::with_capacity(work.len());
        let mut places = Vec::with_capacity(work.len());
        let mut refused = HashSet::new();
        for (place, (id, action)) in work.iter().enumerate() {
            match action.check() {
                _ if refused.contains(id) => outcomes.push(ActionOutcome::Skipped),
                Ok(()) => {
                    parts.push(self.part(id, action));
                    places.push(place);
                    outcomes.push(ActionOutcome::Pending);
                }
                Err(error) => {
                    refused.insert(id);
                    outcomes.push(ActionOutcome::Failed(error));
                }
            }
        }
        let (answers, stopped) = self.batch(&parts).await;
        for (place, answer) in places.into_iter().zip(answers) {
            let action = &work[place].1;
            outcomes[place] = match answer {
                PartOutcome::Done(body) if matches!(action, MessageAction::Copy(_)) => {
                    ActionOutcome::Copied(
                        body.get("id")
                            .and_then(Value::as_str)
                            .and_then(MessageId::from_stored),
                    )
                }
                PartOutcome::Done(_) => ActionOutcome::Done,
                PartOutcome::Failed(error)
                    if *action == MessageAction::DeleteForever
                        && error.kind() == ErrorKind::NotFound =>
                {
                    ActionOutcome::Done
                }
                PartOutcome::Failed(error) => ActionOutcome::Failed(error),
                PartOutcome::Pending => ActionOutcome::Pending,
                PartOutcome::Skipped => ActionOutcome::Skipped,
            };
        }
        ActionReport { outcomes, stopped }
    }

    /// Does the same action to several messages.
    pub async fn act_on_all(&self, ids: &[MessageId], action: &MessageAction) -> ActionReport {
        let work: Vec<(MessageId, MessageAction)> =
            ids.iter().map(|id| (id.clone(), action.clone())).collect();
        self.act(&work).await
    }

    /// Marks every unread message of a folder read that was received up to `until`, whether the
    /// app has it or not; mail that comes in meanwhile stays unread.
    ///
    /// Graph has no such request: the unread messages are listed and marked, until a list brings
    /// none that was not tried.
    pub async fn mark_all_read(&self, folder: &FolderId, until: Timestamp) -> MarkedRead {
        let mut marked = MarkedRead {
            read: Vec::new(),
            failed: Vec::new(),
            stopped: None,
        };
        let mut tried = HashSet::new();
        loop {
            let (found, more) = match self.unread(folder, until).await {
                Ok(found) => found,
                Err(error) => {
                    marked.stopped = Some(error);
                    return marked;
                }
            };
            let ids: Vec<MessageId> = found
                .into_iter()
                .filter(|id| tried.insert(id.clone()))
                .collect();
            if ids.is_empty() {
                // Nothing new, although there is more behind it: Graph lists the same again.
                marked.stopped = more.then_some(GraphError::EndlessRound);
                return marked;
            }
            let report = self.act_on_all(&ids, &MessageAction::SetRead(true)).await;
            for (id, outcome) in ids.into_iter().zip(report.outcomes) {
                match outcome {
                    ActionOutcome::Done | ActionOutcome::Copied(_) => marked.read.push(id),
                    // Deleted or moved away meanwhile: nothing is left to mark.
                    ActionOutcome::Failed(error) if error.kind() == ErrorKind::NotFound => {}
                    ActionOutcome::Failed(error) => marked.failed.push((id, error)),
                    ActionOutcome::Pending | ActionOutcome::Skipped => {}
                }
            }
            if report.stopped.is_some() {
                marked.stopped = report.stopped;
                return marked;
            }
        }
    }

    /// The first unread messages of a folder received up to `until`, and whether there are more.
    async fn unread(
        &self,
        folder: &FolderId,
        until: Timestamp,
    ) -> Result<(Vec<MessageId>, bool), GraphError> {
        let mut url = self.me(["mailFolders", folder.as_str(), "messages"]);
        url.query_pairs_mut()
            .append_pair("$select", "id")
            .append_pair("$top", UNREAD_PAGE)
            .append_pair(
                "$filter",
                &format!(
                    "isRead eq false and receivedDateTime le {}",
                    text::format_timestamp(until)
                ),
            );
        let mut ids = Vec::new();
        for _ in 0..UNREAD_PAGES {
            let body = self.get(url, Request::Plain, &[IMMUTABLE_IDS]).await?;
            let page =
                parse_list(&body.bytes).map_err(|problem| unexpected(body.status, problem))?;
            ids.extend(page.items.iter().filter_map(|item| {
                item.get("id")
                    .and_then(Value::as_str)
                    .and_then(MessageId::from_stored)
            }));
            let Some(next) = page.next else {
                return Ok((ids, false));
            };
            url = self.checked_answer_link(next)?;
        }
        Ok((ids, true))
    }

    fn part<'a>(&self, id: &'a MessageId, action: &MessageAction) -> Part<'a> {
        let (method, verb, body, repeat) = action.request();
        let url = self.me(["messages", id.as_str()].into_iter().chain(verb));
        Part {
            lane: id.as_str(),
            method,
            url: self.inner.config.endpoint.relative(&url),
            prefer: if matches!(action, MessageAction::Copy(_)) {
                WITH_ID
            } else {
                QUIET
            },
            body,
            repeat,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_set_the_properties_microsoft_documents() {
        let day = |day| WallTime::midnight((2026, 12, day), "Europe/Istanbul").unwrap();
        for (action, body) in [
            (MessageAction::SetRead(false), json!({"isRead": false})),
            (
                MessageAction::SetFlag(FlagChange::Clear),
                json!({"flag": {"flagStatus": "notFlagged"}}),
            ),
            (
                MessageAction::SetFlag(FlagChange::Flag),
                json!({"flag": {"flagStatus": "flagged"}}),
            ),
            (
                MessageAction::SetFlag(FlagChange::Complete),
                json!({"flag": {"flagStatus": "complete"}}),
            ),
            (
                MessageAction::SetFlag(FlagChange::FlagUntil {
                    start: day(23),
                    due: day(24),
                }),
                json!({"flag": {
                    "flagStatus": "flagged",
                    "startDateTime":
                        {"dateTime": "2026-12-23T00:00:00", "timeZone": "Europe/Istanbul"},
                    "dueDateTime":
                        {"dateTime": "2026-12-24T00:00:00", "timeZone": "Europe/Istanbul"}
                }}),
            ),
            (
                MessageAction::SetImportance(Importance::High),
                json!({"importance": "high"}),
            ),
            (
                MessageAction::SetImportance(Importance::Low),
                json!({"importance": "low"}),
            ),
            (
                MessageAction::SetCategories(vec!["Travel".into()]),
                json!({"categories": ["Travel"]}),
            ),
            (
                MessageAction::SetInference(Inference::Other),
                json!({"inferenceClassification": "other"}),
            ),
        ] {
            assert_eq!(
                action.request(),
                ("PATCH", None, Some(body), Repeat::Harmless),
                "{action:?}"
            );
        }
    }

    #[test]
    fn moves_copies_and_deletes_are_the_actions_microsoft_documents() {
        let folder = Destination::from(FolderId::from_stored("folder-1").unwrap());
        let to = |id: &str| Some(json!({ "destinationId": id }));
        for (action, verb, body, repeat) in [
            (
                MessageAction::Move(folder.clone()),
                "move",
                to("folder-1"),
                Repeat::Harmless,
            ),
            (
                MessageAction::delete(),
                "move",
                to("deleteditems"),
                Repeat::Harmless,
            ),
            (
                MessageAction::archive(),
                "move",
                to("archive"),
                Repeat::Harmless,
            ),
            (
                MessageAction::Copy(folder),
                "copy",
                to("folder-1"),
                Repeat::Never,
            ),
            (
                MessageAction::junk(),
                "move",
                to("junkemail"),
                Repeat::Harmless,
            ),
            (
                MessageAction::not_junk(),
                "move",
                to("inbox"),
                Repeat::Harmless,
            ),
            (
                MessageAction::DeleteForever,
                "permanentDelete",
                None,
                Repeat::Harmless,
            ),
        ] {
            assert_eq!(
                action.request(),
                ("POST", Some(verb), body, repeat),
                "{action:?}"
            );
        }
    }

    #[test]
    fn category_names_are_checked_and_never_shown() {
        for bad in ["", "  ", "a\nb", &"x".repeat(256)] {
            assert!(matches!(
                check_category(bad),
                Err(GraphError::InvalidInput(_))
            ));
        }
        check_category(&"ü".repeat(255)).unwrap();
        let action = MessageAction::SetCategories(vec!["Divorce".into()]);
        assert_eq!(format!("{action:?}"), "SetCategories(1 names)");
    }
}
