//! Lists of ids, page after page, and the inventory of a mailbox: what a full resync reads.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use my_mail_model::Timestamp;
use serde_json::Value;
use url::Url;

use crate::client::{Call, GmailClient};
use crate::error::GmailError;
use crate::history::HistoryEvent;
use crate::ids::{HistoryId, LabelId, MessageId, PageToken, SystemLabel, ThreadId};
use crate::messages::{Message, message_id, number};
use crate::text;
use crate::tokens::AccessTokens;

/// The most ids in one page ("The maximum allowed value for this field is 500").
pub(crate) const PAGE: usize = 500;
/// The most ids one list may have: far beyond the largest mailbox, and it ends a list that does
/// not.
const MAX_IDS: usize = 20_000_000;
/// How often the lists of an inventory are read while they keep changing.
const MAX_READINGS: u32 = 4;
/// How many doubtful messages are looked at in one go.
const LOOKED_AT_ONCE: usize = 100;
/// The longest search sent, in bytes. An address of a request has to stay far below the 16 KiB
/// servers take.
const MAX_QUERY_BYTES: usize = 4 * 1024;

/// Which messages a list has: those with all the labels that match the search.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ListQuery {
    labels: Vec<LabelId>,
    words: Vec<String>,
    spam_and_trash: bool,
}

impl std::fmt::Debug for ListQuery {
    /// Without the words: they are what the user searches for.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListQuery")
            .field("labels", &self.labels)
            .field("words", &self.words.len())
            .field("spam_and_trash", &self.spam_and_trash)
            .finish()
    }
}

impl ListQuery {
    /// Every message but spam and the bin.
    #[must_use]
    pub fn all() -> Self {
        Self::default()
    }

    /// Every message with this label. Spam and the bin are found by their own labels.
    #[must_use]
    pub fn labelled(label: impl Into<LabelId>) -> Self {
        let label = label.into();
        let hidden = matches!(label.system(), Some(SystemLabel::Spam | SystemLabel::Trash));
        Self {
            labels: vec![label],
            words: Vec::new(),
            spam_and_trash: hidden,
        }
    }

    /// Only those that have this label too.
    #[must_use]
    pub fn and_labelled(mut self, label: impl Into<LabelId>) -> Self {
        self.labels.push(label.into());
        self
    }

    /// Also spam and the bin.
    #[must_use]
    pub fn with_spam_and_trash(mut self) -> Self {
        self.spam_and_trash = true;
        self
    }

    /// Only those that match a search in Gmail's own words (`has:attachment`, `rfc822msgid:…`). It
    /// differs from the web page: no aliases, no search across a conversation, and a date is
    /// midnight in California
    /// (<https://developers.google.com/workspace/gmail/api/guides/filtering>); for dates there is
    /// [`ListQuery::received_after`].
    #[must_use]
    pub fn matching(mut self, search: &str) -> Self {
        self.words.push(search.to_owned());
        self
    }

    /// Only those after this moment, to the second.
    #[must_use]
    pub fn received_after(self, moment: Timestamp) -> Self {
        let seconds = moment.unix_millis().div_euclid(1000);
        self.matching(&format!("after:{seconds}"))
    }

    /// Only those before this moment, to the second.
    #[must_use]
    pub fn received_before(self, moment: Timestamp) -> Self {
        let seconds = moment.unix_millis().div_euclid(1000);
        self.matching(&format!("before:{seconds}"))
    }

    fn write(&self, url: &mut Url) -> Result<(), GmailError> {
        // Cleaned as one line: a control character means nothing to a search.
        let search = text::one_line(&self.words.join(" "), usize::MAX);
        if search.len() > MAX_QUERY_BYTES {
            return Err(GmailError::InvalidInput("the search is too long"));
        }
        let mut query = url.query_pairs_mut();
        query.append_pair("maxResults", &PAGE.to_string());
        for label in &self.labels {
            query.append_pair("labelIds", label.as_str());
        }
        if !search.is_empty() {
            query.append_pair("q", &search);
        }
        if self.spam_and_trash {
            query.append_pair("includeSpamTrash", "true");
        }
        Ok(())
    }
}

/// A message in a list: nothing but its ids.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Listed {
    /// The message.
    pub id: MessageId,
    /// Its conversation.
    pub thread_id: Option<ThreadId>,
}

/// One page of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListPage<I> {
    /// What is in it, the newest first.
    pub items: Vec<I>,
    /// Where the next one begins; `None` at the end.
    pub next: Option<PageToken>,
    /// About how many there are in all, when Gmail says.
    pub estimate: Option<u64>,
}

impl<I> ListPage<I> {
    pub(crate) fn parse(
        value: &Value,
        list: &str,
        item: impl Fn(&Value) -> Result<I, &'static str>,
    ) -> Result<Self, &'static str> {
        let items = match value.get(list) {
            // An empty page has no list at all.
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(items)) if items.len() <= PAGE => {
                items.iter().map(item).collect::<Result<_, _>>()?
            }
            Some(Value::Array(_)) => return Err("the page has more than was asked for"),
            Some(_) => return Err("the list in the answer is none"),
        };
        Ok(Self {
            items,
            next: next_page(value)?,
            estimate: number(&value["resultSizeEstimate"]),
        })
    }
}

/// `nextPageToken`. One that cannot be used is a fault, not the end: the rest would be missing
/// unnoticed.
pub(crate) fn next_page(value: &Value) -> Result<Option<PageToken>, &'static str> {
    match value.get("nextPageToken") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(token)) if token.is_empty() => Ok(None),
        Some(token) => token
            .as_str()
            .and_then(PageToken::new)
            .map(Some)
            .ok_or("the next page in the answer has no usable name"),
    }
}

/// Follows the pages of a list, and notices one that does not end.
#[derive(Default)]
pub(crate) struct Pages {
    seen: HashSet<PageToken>,
    items: usize,
}

impl Pages {
    /// After a page with `items` items: whether `next` may be read.
    pub(crate) fn follow(
        &mut self,
        items: usize,
        next: Option<PageToken>,
        most: usize,
    ) -> Result<Option<PageToken>, GmailError> {
        self.items += items;
        match next {
            Some(token) if self.items > most || !self.seen.insert(token.clone()) => {
                Err(GmailError::EndlessList)
            }
            next => Ok(next),
        }
    }
}

fn listed(value: &Value) -> Result<Listed, &'static str> {
    Ok(Listed {
        id: message_id(value)?,
        thread_id: value["threadId"].as_str().and_then(ThreadId::new),
    })
}

/// What a mailbox has, by id: what a full resync compares with what is stored.
///
/// It proves only what is **there**. A list can lack a message that exists: messages move between
/// the pages while they are read, and one wrong empty answer lacks all of them. So the lists cannot
/// be asked who is absent; [`Inventory::compare`] gives those as [`Doubtful`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inventory {
    cursor: HistoryId,
    messages: Vec<Listed>,
    by_label: BTreeMap<LabelId, HashSet<MessageId>>,
    is_complete: bool,
}

/// What an [`Inventory`] says about the messages that are stored.
#[derive(Debug, PartialEq, Eq)]
pub struct Difference<'i> {
    /// Messages that are not stored, the newest first: fetch them.
    pub new: Vec<&'i Listed>,
    /// Stored messages that have labels they were not stored with: add these.
    pub labelled: Vec<(MessageId, BTreeSet<LabelId>)>,
    /// Stored messages that seem to be gone, or to have lost a label. Whether they did is not known
    /// before [`GmailClient::look_at`].
    pub doubtful: Doubtful,
}

/// Stored messages a list lacks. That proves nothing, so this says no more than how many they are;
/// [`GmailClient::look_at`] asks Gmail about each and is the only way to learn which are gone.
#[derive(Debug, Default, PartialEq, Eq)]
#[must_use = "nothing about these messages is known before `GmailClient::look_at`"]
pub struct Doubtful(Vec<MessageId>);

impl Doubtful {
    /// How many are left to be looked at.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether none is left.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// What Gmail said about messages that were in doubt.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Looked {
    /// Gmail has them no more: remove them.
    pub gone: Vec<MessageId>,
    /// They are there, with these labels (the bin's among them, if they are in it): set them.
    pub there: Vec<Message>,
}

impl Inventory {
    /// Where the next [`GmailClient::changes_since`] begins. It is from before the lists were read,
    /// so nothing that happened meanwhile is missed; some of it may be told twice.
    #[must_use]
    pub fn cursor(&self) -> HistoryId {
        self.cursor
    }

    /// Whether the lists were read until they agreed and nothing left them meanwhile. If not, what
    /// they say is still right and may be stored, but a new message or label may be missing: take
    /// another inventory at a quieter moment.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.is_complete
    }

    /// Every message with the labels it was listed under, the newest first: for a store that compares by itself. A label that is
    /// not there is in doubt, as in [`Inventory::compare`].
    #[must_use]
    pub fn into_messages(self) -> Vec<(MessageId, Vec<LabelId>)> {
        let mut labels: HashMap<MessageId, Vec<LabelId>> =
            HashMap::with_capacity(self.messages.len());
        for (label, messages) in self.by_label {
            for id in messages {
                labels.entry(id).or_default().push(label.clone());
            }
        }
        self.messages
            .into_iter()
            .map(|listed| {
                let labels = labels.remove(&listed.id).unwrap_or_default();
                (listed.id, labels)
            })
            .collect()
    }

    /// Compares it with the messages that are stored and their labels. Labels the inventory was not
    /// asked for are left out of it.
    #[must_use]
    pub fn compare(
        &self,
        stored: impl IntoIterator<Item = (MessageId, BTreeSet<LabelId>)>,
    ) -> Difference<'_> {
        let there: HashSet<&MessageId> = self.messages.iter().map(|listed| &listed.id).collect();
        let mut known = HashSet::new();
        let mut labelled = Vec::new();
        let mut doubtful = Vec::new();
        for (id, labels) in stored {
            known.insert(id.clone());
            let has_lost_one = labels.iter().any(|label| {
                self.by_label
                    .get(label)
                    .is_some_and(|messages| !messages.contains(&id))
            });
            if has_lost_one || !there.contains(&id) {
                doubtful.push(id);
                continue;
            }
            let more: BTreeSet<LabelId> = self
                .by_label
                .iter()
                .filter(|(label, messages)| messages.contains(&id) && !labels.contains(*label))
                .map(|(label, _)| label.clone())
                .collect();
            if !more.is_empty() {
                labelled.push((id, more));
            }
        }
        Difference {
            new: self
                .messages
                .iter()
                .filter(|listed| !known.contains(&listed.id))
                .collect(),
            labelled,
            doubtful: Doubtful(doubtful),
        }
    }

    /// Adds what another reading found, and says whether that was anything.
    fn add(&mut self, messages: Vec<Listed>, by_label: Vec<(LabelId, Vec<Listed>)>) -> bool {
        let mut known: HashSet<MessageId> = self
            .messages
            .iter()
            .map(|listed| listed.id.clone())
            .collect();
        let before = self.messages.len();
        let mut has_more = false;
        let labelled = by_label.iter().flat_map(|(_, listed)| listed).cloned();
        // A message under a label is there, whether the list of all has it or not.
        for listed in messages.into_iter().chain(labelled) {
            if known.insert(listed.id.clone()) {
                self.messages.push(listed);
            }
        }
        has_more |= self.messages.len() > before;
        for (label, listed) in by_label {
            let ids = self.by_label.entry(label).or_default();
            for listed in listed {
                has_more |= ids.insert(listed.id);
            }
        }
        has_more
    }
}

impl<T: AccessTokens> GmailClient<T> {
    /// One page of up to 500 messages, the newest first, by their ids alone. Five quota units.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`].
    pub async fn message_page(
        &self,
        query: &ListQuery,
        page: Option<&PageToken>,
    ) -> Result<ListPage<Listed>, GmailError> {
        let mut url = self.me(["messages"]);
        query.write(&mut url)?;
        if let Some(page) = page {
            url.query_pairs_mut()
                .append_pair("pageToken", page.as_str());
        }
        self.json(&Call::get(url, 5))
            .await?
            .read(|value| ListPage::parse(value, "messages", listed))
    }

    /// Every message of a list, by id, each one once: it may move to another page while the list is
    /// read.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`]; [`GmailError::EndlessList`] when the pages go round in a circle.
    pub async fn all_messages(&self, query: &ListQuery) -> Result<Vec<Listed>, GmailError> {
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        let mut pages = Pages::default();
        let mut next = None;
        loop {
            let page = self.message_page(query, next.as_ref()).await?;
            let count = page.items.len();
            found.extend(
                page.items
                    .into_iter()
                    .filter(|message| seen.insert(message.id.clone())),
            );
            next = pages.follow(count, page.next, MAX_IDS)?;
            if next.is_none() {
                return Ok(found);
            }
        }
    }

    /// The recovery after [`ErrorKind::HistoryExpired`](crate::ErrorKind::HistoryExpired), without
    /// reading every message again: every id, and who has each of `labels`, for five quota units
    /// per five hundred. The lists are read at least twice, until a reading adds nothing and no
    /// message left one meanwhile; what any of them had counts.
    ///
    /// With `since`, only messages after that moment (my-mail keeps a few months). Compare only
    /// stored messages that are newer: an older one is not in the inventory and would be looked at
    /// for nothing.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`]. A label that is gone meanwhile is
    /// [`ErrorKind::NotFound`](crate::ErrorKind::NotFound) or a refusal: read the labels again
    /// first.
    pub async fn inventory(
        &self,
        labels: &[LabelId],
        since: Option<Timestamp>,
    ) -> Result<Inventory, GmailError> {
        let within = |query: ListQuery| match since {
            Some(since) => query.received_after(since),
            None => query,
        };
        // Before the lists: what happens while they are read is in the history from here on.
        let mut before = self.profile().await?.history_id;
        let mut inventory = Inventory {
            cursor: before,
            messages: Vec::new(),
            by_label: BTreeMap::new(),
            is_complete: false,
        };
        for reading in 0..MAX_READINGS {
            if reading > 0 {
                before = self.profile().await?.history_id;
            }
            let messages = self
                .all_messages(&within(ListQuery::all().with_spam_and_trash()))
                .await?;
            let mut by_label = Vec::with_capacity(labels.len());
            for label in labels {
                let query = within(ListQuery::labelled(label.clone()).with_spam_and_trash());
                by_label.push((label.clone(), self.all_messages(&query).await?));
            }
            let has_more = inventory.add(messages, by_label);
            if reading > 0 && !has_more && !self.anything_left_since(before).await? {
                inventory.is_complete = true;
                break;
            }
        }
        if !inventory.is_complete {
            tracing::debug!("the mailbox did not rest while it was listed");
        }
        Ok(inventory)
    }

    /// Whether a message was deleted or lost a label since `cursor`: those behind it in a list move
    /// up, and one may slip from a page not read yet to one already read. The events themselves are
    /// looked at, not their sum: a message that came and left is nothing to a store, but it moved
    /// the others.
    async fn anything_left_since(&self, cursor: HistoryId) -> Result<bool, GmailError> {
        let mut pages = Pages::default();
        let mut next = None;
        loop {
            let page = self.history_page(cursor, next.as_ref()).await?;
            let left = page
                .records
                .iter()
                .flat_map(|record| &record.events)
                .any(|event| {
                    matches!(
                        event,
                        HistoryEvent::Deleted { .. } | HistoryEvent::LabelsRemoved { .. }
                    )
                });
            if left {
                return Ok(true);
            }
            next = pages.follow(page.records.len(), page.next, MAX_IDS)?;
            if next.is_none() {
                return Ok(false);
            }
        }
    }

    /// Asks Gmail about the next hundred of the messages that were in doubt, twenty quota units
    /// each, and takes them out of `doubtful`. Call it until none is left; after an error they are
    /// still there.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`]: then nothing is known about them, and nothing may be removed.
    pub async fn look_at(&self, doubtful: &mut Doubtful) -> Result<Looked, GmailError> {
        let from = doubtful.0.len().saturating_sub(LOOKED_AT_ONCE);
        let ids = &doubtful.0[from..];
        let mut looked = Looked::default();
        for (id, message) in ids.iter().zip(self.message_labels(ids).await?) {
            match message {
                Some(message) => looked.there.push(message),
                None => looked.gone.push(id.clone()),
            }
        }
        doubtful.0.truncate(from);
        Ok(looked)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn written(query: &ListQuery) -> Vec<(String, String)> {
        let mut url = Url::parse("https://gmail.example/").unwrap();
        query.write(&mut url).unwrap();
        url.query_pairs()
            .map(|(name, value)| (name.into_owned(), value.into_owned()))
            .skip(1)
            .collect()
    }

    #[test]
    fn a_query_says_what_was_meant() {
        assert_eq!(written(&ListQuery::all()), []);
        let query = ListQuery::labelled(SystemLabel::Inbox)
            .and_labelled(SystemLabel::Unread)
            .matching("from:ada\n\"x y\"")
            .received_after(Timestamp::from_unix_millis(1_388_552_400_999))
            .received_before(Timestamp::from_unix_millis(-1));
        assert_eq!(
            written(&query),
            [
                ("labelIds", "INBOX"),
                ("labelIds", "UNREAD"),
                ("q", "from:ada \"x y\" after:1388552400 before:-1"),
            ]
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
        );
        assert!(!format!("{query:?}").contains("ada"));
        let trash = written(&ListQuery::labelled(SystemLabel::Trash));
        assert!(trash.contains(&("includeSpamTrash".to_owned(), "true".to_owned())));
        let long = ListQuery::all().matching(&"x".repeat(MAX_QUERY_BYTES + 1));
        assert!(matches!(
            long.write(&mut Url::parse("https://gmail.example/").unwrap()),
            Err(GmailError::InvalidInput(_))
        ));
    }

    #[test]
    fn pages_are_read_and_odd_ones_refused() {
        let parse = |value: Value| ListPage::parse(&value, "messages", listed);
        let page = parse(json!({
            "messages": [{"id": "1", "threadId": "t"}], "nextPageToken": "p", "resultSizeEstimate": 9
        }))
        .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.next.unwrap().as_str(), "p");
        assert_eq!(page.estimate, Some(9));
        let empty = parse(json!({"resultSizeEstimate": 0, "nextPageToken": ""})).unwrap();
        assert!(empty.items.is_empty() && empty.next.is_none());
        for bad in [
            json!({"messages": {}}),
            json!({"messages": [{}]}),
            json!({"messages": [], "nextPageToken": "a b"}),
            json!({"messages": [], "nextPageToken": 7}),
            json!({"messages": vec![json!({"id": "1"}); PAGE + 1]}),
        ] {
            assert!(parse(bad).is_err());
        }
    }

    #[test]
    fn pages_that_go_round_are_noticed() {
        let token = |text: &str| PageToken::new(text);
        let mut pages = Pages::default();
        assert_eq!(pages.follow(5, token("a"), 20).unwrap(), token("a"));
        assert_eq!(pages.follow(5, token("b"), 20).unwrap(), token("b"));
        assert!(matches!(
            pages.follow(5, token("a"), 20),
            Err(GmailError::EndlessList)
        ));
        let mut pages = Pages::default();
        assert!(pages.follow(21, token("a"), 20).is_err());
        assert!(pages.follow(21, None, 20).unwrap().is_none());
    }

    #[test]
    fn an_inventory_tells_what_is_there_and_doubts_the_rest() {
        let id = |id: &str| MessageId::new(id).unwrap();
        let listed = |text: &str| Listed {
            id: id(text),
            thread_id: None,
        };
        let labels = |labels: &[SystemLabel]| -> BTreeSet<LabelId> {
            labels.iter().map(|label| label.id()).collect()
        };
        let mut inventory = Inventory {
            cursor: HistoryId::new(1),
            messages: Vec::new(),
            by_label: BTreeMap::new(),
            is_complete: false,
        };
        let inbox = SystemLabel::Inbox.id();
        assert!(inventory.add(
            vec![listed("c"), listed("b"), listed("a")],
            vec![(inbox.clone(), vec![listed("a"), listed("d")])]
        ));
        assert!(!inventory.add(Vec::new(), vec![(inbox.clone(), Vec::new())]));
        assert!(inventory.add(Vec::new(), vec![(inbox, vec![listed("c")])]));
        let difference = inventory.compare([
            (id("a"), labels(&[SystemLabel::Starred])),
            (id("b"), labels(&[SystemLabel::Inbox])),
            (id("c"), labels(&[SystemLabel::Inbox])),
            (id("x"), labels(&[])),
        ]);
        // Known by its label alone.
        assert_eq!(difference.new, [&listed("d")]);
        assert_eq!(
            difference.labelled,
            [(id("a"), labels(&[SystemLabel::Inbox]))]
        );
        assert_eq!(difference.doubtful, Doubtful(vec![id("b"), id("x")]));
        let inbox = vec![SystemLabel::Inbox.id()];
        assert_eq!(
            inventory.into_messages(),
            [
                (id("c"), inbox.clone()),
                (id("b"), Vec::new()),
                (id("a"), inbox.clone()),
                (id("d"), inbox),
            ]
        );
    }
}
