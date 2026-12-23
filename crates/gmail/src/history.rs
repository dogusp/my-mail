//! What changed in the mailbox since a cursor (`history.list`).
//!
//! One cursor covers the whole mailbox. It is good for "at least a week", "in some rare
//! circumstances" only hours; then Gmail answers `404`, and the mailbox is read again
//! ([`GmailClient::inventory`])
//! (<https://developers.google.com/workspace/gmail/api/reference/rest/v1/users.history/list>).

use std::collections::{BTreeSet, HashMap};

use serde_json::Value;

use crate::client::{Call, GmailClient};
use crate::error::GmailError;
use crate::ids::{HistoryId, LabelId, MessageId, PageToken, ThreadId};
use crate::lists::{ListPage, PAGE, Pages, next_page};
use crate::messages::{label_ids, message_id, number};
use crate::tokens::AccessTokens;

/// The most records one round reads. More than that is no faster than an inventory.
const MAX_RECORDS: usize = 200_000;
/// The most changes read of one record. One change of the user's can touch a thousand messages
/// (`batchModify`).
const MAX_CHANGES_IN_RECORD: usize = 100_000;

/// One thing that happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryEvent {
    /// A message came into the mailbox.
    Added {
        /// The message.
        id: MessageId,
        /// Its conversation.
        thread_id: Option<ThreadId>,
        /// The labels it had, when Gmail says; it usually gives ids alone.
        labels: Vec<LabelId>,
    },
    /// A message left the mailbox for good. One that went into the bin only got a label.
    Deleted {
        /// The message.
        id: MessageId,
    },
    /// Labels were put on a message.
    LabelsAdded {
        /// The message.
        id: MessageId,
        /// The labels.
        labels: Vec<LabelId>,
    },
    /// Labels were taken off a message.
    LabelsRemoved {
        /// The message.
        id: MessageId,
        /// The labels.
        labels: Vec<LabelId>,
    },
}

/// Everything one record of the history holds. In which order it happened, Gmail does not say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryRecord {
    /// Its place in the history.
    pub id: HistoryId,
    /// What happened.
    pub events: Vec<HistoryEvent>,
}

/// One page of the history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryPage {
    /// Its records, the oldest first.
    pub records: Vec<HistoryRecord>,
    /// Where the next one begins; `None` at the end.
    pub next: Option<PageToken>,
    /// Where the mailbox stands: the next cursor, once the last page was read.
    pub now: HistoryId,
}

impl HistoryPage {
    pub(crate) fn parse(value: &Value) -> Result<Self, &'static str> {
        let page = ListPage::parse(value, "history", HistoryRecord::parse)?;
        Ok(Self {
            records: page.items,
            next: next_page(value)?,
            now: number(&value["historyId"])
                .map(HistoryId::new)
                .ok_or("the history in the answer does not say where it ends")?,
        })
    }
}

impl HistoryRecord {
    fn parse(value: &Value) -> Result<Self, &'static str> {
        let id = number(&value["id"])
            .map(HistoryId::new)
            .ok_or("a record of the history has no number")?;
        let mut events = Vec::new();
        for (field, event) in [
            (
                "messagesAdded",
                added as fn(&Value) -> Result<HistoryEvent, &'static str>,
            ),
            ("labelsRemoved", |change| {
                Ok(HistoryEvent::LabelsRemoved {
                    id: message_id(&change["message"])?,
                    labels: label_ids(&change["labelIds"]),
                })
            }),
            ("labelsAdded", |change| {
                Ok(HistoryEvent::LabelsAdded {
                    id: message_id(&change["message"])?,
                    labels: label_ids(&change["labelIds"]),
                })
            }),
            ("messagesDeleted", |change| {
                Ok(HistoryEvent::Deleted {
                    id: message_id(&change["message"])?,
                })
            }),
        ] {
            for change in value[field].as_array().into_iter().flatten() {
                if events.len() == MAX_CHANGES_IN_RECORD {
                    return Err("a record of the history has too many changes");
                }
                events.push(event(change)?);
            }
        }
        Ok(Self { id, events })
    }
}

fn added(change: &Value) -> Result<HistoryEvent, &'static str> {
    let message = &change["message"];
    Ok(HistoryEvent::Added {
        id: message_id(message)?,
        thread_id: message["threadId"].as_str().and_then(ThreadId::new),
        labels: label_ids(&message["labelIds"]),
    })
}

/// What has to be done about one message, after everything that happened to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageChange {
    /// It is new: fetch it. (It may be gone again by then.)
    Arrived,
    /// It is gone for good.
    Gone,
    /// Put these labels on it and take those off; the rest of it did not change.
    Labels {
        /// Labels it has now.
        added: BTreeSet<LabelId>,
        /// Labels it does not have any more.
        removed: BTreeSet<LabelId>,
    },
    /// Its labels changed in a way the history leaves open: fetch them
    /// ([`GmailClient::message_labels`]).
    Look,
}

/// Everything that changed since a cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changes {
    /// The next cursor. Keep it in the same transaction as the changes.
    pub cursor: HistoryId,
    /// One change for each message, in the order they were first touched.
    pub messages: Vec<(MessageId, MessageChange)>,
}

/// Adds up the records of a round.
#[derive(Debug, Default)]
pub(crate) struct Summary {
    order: Vec<MessageId>,
    changes: HashMap<MessageId, MessageChange>,
}

impl Summary {
    pub(crate) fn add(&mut self, record: HistoryRecord) {
        // Within a record a label put on and taken off again may have been either last.
        let mut touched: HashMap<(MessageId, LabelId), bool> = HashMap::new();
        for event in record.events {
            match event {
                HistoryEvent::Added { id, .. } => self.set(&id, MessageChange::Arrived),
                HistoryEvent::Deleted { id } => self.set(&id, MessageChange::Gone),
                HistoryEvent::LabelsAdded { id, labels } => {
                    self.labels(&id, labels, true, &mut touched);
                }
                HistoryEvent::LabelsRemoved { id, labels } => {
                    self.labels(&id, labels, false, &mut touched);
                }
            }
        }
    }

    fn entry(&mut self, id: &MessageId) -> &mut MessageChange {
        if !self.changes.contains_key(id) {
            self.order.push(id.clone());
        }
        self.changes
            .entry(id.clone())
            .or_insert_with(|| MessageChange::Labels {
                added: BTreeSet::new(),
                removed: BTreeSet::new(),
            })
    }

    fn set(&mut self, id: &MessageId, change: MessageChange) {
        *self.entry(id) = change;
    }

    fn labels(
        &mut self,
        id: &MessageId,
        labels: Vec<LabelId>,
        put_on: bool,
        touched: &mut HashMap<(MessageId, LabelId), bool>,
    ) {
        let open = labels.iter().any(|label| {
            touched
                .insert((id.clone(), label.clone()), put_on)
                .is_some_and(|before| before != put_on)
        });
        let entry = self.entry(id);
        let MessageChange::Labels { added, removed } = entry else {
            // It is fetched anyway, or gone.
            return;
        };
        if open {
            *entry = MessageChange::Look;
            return;
        }
        for label in labels {
            if put_on {
                removed.remove(&label);
                added.insert(label);
            } else {
                added.remove(&label);
                removed.insert(label);
            }
        }
    }

    pub(crate) fn finish(mut self, cursor: HistoryId) -> Changes {
        let messages = self
            .order
            .into_iter()
            .filter_map(|id| self.changes.remove(&id).map(|change| (id, change)))
            .collect();
        Changes { cursor, messages }
    }
}

impl<T: AccessTokens> GmailClient<T> {
    /// One page of the history since `cursor`. Two quota units.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`]; [`GmailError::HistoryExpired`] when the history does not reach back that
    /// far.
    pub async fn history_page(
        &self,
        cursor: HistoryId,
        page: Option<&PageToken>,
    ) -> Result<HistoryPage, GmailError> {
        let mut url = self.me(["history"]);
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair("startHistoryId", &cursor.to_string())
                .append_pair("maxResults", &PAGE.to_string());
            if let Some(page) = page {
                query.append_pair("pageToken", page.as_str());
            }
        }
        match self.json(&Call::get(url, 2)).await {
            Ok(answer) => answer.read(HistoryPage::parse),
            Err(GmailError::NotFound(error)) => Err(GmailError::HistoryExpired(error)),
            Err(error) => Err(error),
        }
    }

    /// Everything that changed since `cursor`, added up for each message, and the next cursor.
    ///
    /// # Errors
    ///
    /// As [`GmailClient::history_page`]; [`GmailError::EndlessList`] when so much changed that an
    /// inventory is the shorter way: do as if the history had expired.
    pub async fn changes_since(&self, cursor: HistoryId) -> Result<Changes, GmailError> {
        let mut summary = Summary::default();
        let mut pages = Pages::default();
        let mut next = None;
        let mut now: Option<HistoryId> = None;
        loop {
            let page = self.history_page(cursor, next.as_ref()).await?;
            // The first page's, which is the lowest: whether a later page tells what happened while
            // the round was read, no page says. So it may be told twice, never missed.
            now = Some(now.map_or(page.now, |now| now.min(page.now)));
            let count = page.records.len();
            for record in page.records {
                summary.add(record);
            }
            next = pages.follow(count, page.next, MAX_RECORDS)?;
            if next.is_none() {
                // The history never runs backwards; a cursor that did would tell everything twice.
                return Ok(summary.finish(now.unwrap_or(cursor).max(cursor)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::json;

    use super::*;

    fn id(text: &str) -> MessageId {
        MessageId::new(text).unwrap()
    }

    fn label(text: &str) -> LabelId {
        LabelId::new(text).unwrap()
    }

    fn labels(texts: &[&str]) -> BTreeSet<LabelId> {
        texts.iter().map(|text| label(text)).collect()
    }

    fn changes(records: &[Value]) -> Vec<(MessageId, MessageChange)> {
        let page = HistoryPage::parse(&json!({"history": records, "historyId": "99"})).unwrap();
        let mut summary = Summary::default();
        for record in page.records {
            summary.add(record);
        }
        summary.finish(page.now).messages
    }

    #[test]
    fn a_page_is_read() {
        let page = HistoryPage::parse(&json!({
            "history": [
                {"id": "10", "messages": [{"id": "a", "threadId": "a"}],
                 "messagesAdded": [{"message": {"id": "a", "threadId": "t", "labelIds": ["INBOX"]}}]},
                {"id": 11, "labelsAdded": [{"message": {"id": "a"}, "labelIds": ["STARRED"]}]},
                {"id": "12"},
            ],
            "nextPageToken": "p", "historyId": "12",
        }))
        .unwrap();
        assert_eq!(page.now, HistoryId::new(12));
        assert_eq!(page.records.len(), 3);
        assert_eq!(
            page.records[0].events,
            [HistoryEvent::Added {
                id: id("a"),
                thread_id: ThreadId::new("t"),
                labels: vec![label("INBOX")],
            }]
        );
        assert_eq!(page.records[2].events, []);
        // Nothing changed.
        let quiet = HistoryPage::parse(&json!({"historyId": "12"})).unwrap();
        assert!(quiet.records.is_empty() && quiet.next.is_none());
    }

    #[test]
    fn odd_pages_are_refused() {
        for bad in [
            json!({}),
            json!([]),
            json!({"historyId": "x"}),
            json!({"historyId": "1", "history": 5}),
            json!({"historyId": "1", "history": [{}]}),
            json!({"historyId": "1", "history": [{"id": "1", "messagesAdded": [{}]}]}),
            json!({"historyId": "1", "history": [{"id": "1", "messagesDeleted": [{"message": {"id": "a b"}}]}]}),
            json!({"historyId": "1", "nextPageToken": {}}),
        ] {
            assert!(HistoryPage::parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn changes_add_up_for_each_message() {
        let on = |id: &str, label: &str| json!({"message": {"id": id}, "labelIds": [label]});
        let of = |id: &str| json!({"message": {"id": id}});
        assert_eq!(
            changes(&[
                json!({"id": "1", "labelsAdded": [on("a", "STARRED")], "labelsRemoved": [on("a", "UNREAD")]}),
                json!({"id": "2", "messagesAdded": [of("b")], "labelsAdded": [on("b", "INBOX")]}),
                json!({"id": "3", "labelsRemoved": [on("a", "STARRED"), on("b", "UNREAD")]}),
                json!({"id": "4", "messagesAdded": [of("c")]}),
                json!({"id": "5", "messagesDeleted": [of("c"), of("d")]}),
                json!({"id": "6", "labelsRemoved": [on("d", "INBOX")]}),
                json!({"id": "7", "labelsAdded": [on("e", "INBOX")], "labelsRemoved": [on("e", "INBOX")]}),
                json!({"id": "8", "labelsAdded": [on("e", "STARRED")]}),
            ]),
            [
                (
                    id("a"),
                    MessageChange::Labels {
                        added: labels(&[]),
                        removed: labels(&["STARRED", "UNREAD"]),
                    }
                ),
                (id("b"), MessageChange::Arrived),
                (id("c"), MessageChange::Gone),
                (id("d"), MessageChange::Gone),
                (id("e"), MessageChange::Look),
            ]
        );
    }

    /// What a step of the history does to a message with these labels.
    #[derive(Debug, Clone)]
    enum Step {
        On(usize, &'static str),
        Off(usize, &'static str),
        Delete(usize),
        Add,
    }

    const LABELS: &[&str] = &["INBOX", "UNREAD", "STARRED", "Label_1"];

    fn step() -> impl Strategy<Value = Step> {
        let label = prop::sample::select(LABELS);
        prop_oneof![
            4 => (0usize..6, label.clone()).prop_map(|(at, label)| Step::On(at, label)),
            4 => (0usize..6, label).prop_map(|(at, label)| Step::Off(at, label)),
            1 => (0usize..6).prop_map(Step::Delete),
            1 => Just(Step::Add),
        ]
    }

    proptest! {
        /// Whoever applies the summary to what they had, and fetches what it says to fetch, has the
        /// mailbox.
        #[test]
        fn the_summary_leads_to_the_mailbox(steps in prop::collection::vec(prop::collection::vec(step(), 1..4), 0..25)) {
            let mut server: HashMap<MessageId, BTreeSet<LabelId>> =
                (0..3).map(|n| (id(&format!("m{n}")), labels(&["INBOX"]))).collect();
            let mut ours = server.clone();
            let mut born = 3;
            let mut summary = Summary::default();
            for (at, steps) in steps.into_iter().enumerate() {
                let mut events = Vec::new();
                for step in steps {
                    match step {
                        Step::Add => {
                            let id = id(&format!("m{born}"));
                            born += 1;
                            server.insert(id.clone(), labels(&["INBOX", "UNREAD"]));
                            events.push(HistoryEvent::Added { id, thread_id: None, labels: Vec::new() });
                        }
                        Step::Delete(at) => {
                            let id = id(&format!("m{at}"));
                            if server.remove(&id).is_some() {
                                events.push(HistoryEvent::Deleted { id });
                            }
                        }
                        Step::On(at, name) => {
                            let id = id(&format!("m{at}"));
                            if let Some(on) = server.get_mut(&id) && on.insert(label(name)) {
                                events.push(HistoryEvent::LabelsAdded { id, labels: vec![label(name)] });
                            }
                        }
                        Step::Off(at, name) => {
                            let id = id(&format!("m{at}"));
                            if let Some(on) = server.get_mut(&id) && on.remove(&label(name)) {
                                events.push(HistoryEvent::LabelsRemoved { id, labels: vec![label(name)] });
                            }
                        }
                    }
                }
                // As the answer has them: by kind, not in order.
                events.sort_by_key(|event| match event {
                    HistoryEvent::Added { .. } => 0,
                    HistoryEvent::LabelsRemoved { .. } => 1,
                    HistoryEvent::LabelsAdded { .. } => 2,
                    HistoryEvent::Deleted { .. } => 3,
                });
                summary.add(HistoryRecord { id: HistoryId::new(at as u64), events });
            }
            for (id, change) in summary.finish(HistoryId::new(0)).messages {
                match change {
                    MessageChange::Gone => { ours.remove(&id); }
                    MessageChange::Labels { added, removed } => {
                        prop_assert!(added.is_disjoint(&removed));
                        let on = ours.get_mut(&id).unwrap();
                        on.retain(|label| !removed.contains(label));
                        on.extend(added);
                    }
                    MessageChange::Arrived | MessageChange::Look => match server.get(&id) {
                        Some(now) => { ours.insert(id, now.clone()); }
                        None => { ours.remove(&id); }
                    },
                }
            }
            prop_assert_eq!(ours, server);
        }

        #[test]
        fn no_json_makes_it_panic(field in "(id|historyId|history|messagesAdded|labelIds|message|x)", text in "\\PC{0,12}") {
            let inner = json!({field.clone(): [{field.clone(): text}, text], "id": "1"});
            let _ = HistoryPage::parse(&json!({"historyId": "1", "history": [inner]}));
            let _ = HistoryPage::parse(&json!({field: text}));
        }
    }
}
