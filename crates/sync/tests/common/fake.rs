//! A fake Microsoft Graph that behaves like a mailbox (`wiremock`, on this computer): it holds
//! folders and messages, answers delta rounds page by page with the documented rules, and can be
//! told to fail. Synthetic values only.
//!
//! What it follows, from Microsoft's delta query documentation: a round pages through
//! `@odata.nextLink` and ends with an `@odata.deltaLink`; changes made while a round is read come
//! with the next one; a changed item carries at least the changed properties; an item that left
//! comes as `@removed`; an expired token is `410 Gone`. Like the real one, it reports a removed
//! folder but not the folders that were under it.

#![allow(dead_code, reason = "each test file uses a different part")]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use my_mail_auth::AccessToken;
use my_mail_graph::{
    AccessTokens, GraphConfig, GraphEndpoint, RetryPolicy, TokenProblem, TokenUnavailable,
};
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate, matchers};

#[path = "fake_calendar.rs"]
mod calendar;
#[allow(unused_imports, reason = "each test file uses a different part")]
pub(crate) use calendar::{Book, Mail};
#[path = "fake_files.rs"]
mod files;
#[allow(unused_imports, reason = "each test file uses a different part")]
pub(crate) use files::FileOn;
#[path = "fake_people.rs"]
mod people;
#[allow(unused_imports, reason = "each test file uses a different part")]
pub(crate) use people::{AddressBook, MAIN_FOLDER};
#[path = "fake_rules.rs"]
mod rules;
#[allow(unused_imports, reason = "each test file uses a different part")]
pub(crate) use rules::Rules;
#[path = "fake_writes.rs"]
mod writes;
#[allow(unused_imports, reason = "each test file uses a different part")]
pub(crate) use writes::Trouble;

pub(crate) const ROOT: &str = "root";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Folder {
    pub(crate) parent: String,
    pub(crate) name: String,
    pub(crate) hidden: bool,
    pub(crate) search: bool,
}

/// What was deleted for good: a message or a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Destruction {
    pub(crate) id: String,
    /// The folder it was in and those that lies in (for a folder: itself first), as the mailbox had said
    /// last; empty when nobody had asked.
    pub(crate) way: Vec<Step>,
    /// How long before that was said of the thing itself.
    pub(crate) age: Duration,
    /// The same way as it really was at that moment.
    pub(crate) really: Vec<String>,
}

/// One folder on a way up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Step {
    pub(crate) folder: String,
    /// How long before the mailbox had said where this folder lies; `None` when it was never asked.
    pub(crate) age: Option<Duration>,
}

/// What an address through a folder (`/mailFolders/{id}/messages/{id}`) finds. Microsoft does not say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Addresses {
    /// Only what is in that folder.
    ByPlace,
    /// Whatever has the id, wherever it is.
    ById,
    /// Nothing, ever.
    Broken,
}

/// The requests that ask about one thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    Message,
    Folder,
}

/// Something that happens in the mailbox right after it said how something is.
type Afterwards = Box<dyn FnOnce(&mut State) + Send>;

#[derive(Debug, Clone)]
struct FolderLook {
    parent: String,
    empty: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Message {
    pub(crate) folder: String,
    pub(crate) subject: String,
    pub(crate) read: bool,
    /// Its flag, in Graph's words: `notFlagged`, `flagged`, `complete`.
    pub(crate) flag: String,
    /// The flag's `startDateTime` and `dueDateTime`.
    pub(crate) days: Option<(Value, Value)>,
    pub(crate) categories: Vec<String>,
    /// Seconds after 2026-01-01.
    pub(crate) received: u32,
    pub(crate) to: String,
    pub(crate) focused: bool,
    pub(crate) conversation: String,
    /// Properties it has instead of, or besides, the usual ones: who it is from, that it has
    /// attachments, its body.
    pub(crate) properties: serde_json::Map<String, Value>,
    pub(crate) files: Vec<files::FileOn>,
}

/// Something that happened to a message, as the folder it concerns reports it.
struct Touch {
    seq: u64,
    folder: String,
    message: String,
    /// Which property changed; `None` for a message that came or went.
    property: Option<&'static str>,
}

struct Round {
    /// The folder of a message round; `None` for the folder list.
    folder: Option<String>,
    ids: Vec<String>,
    since: Option<u64>,
    /// When it began: the next round starts there.
    began: u64,
}

struct Fault {
    part: String,
    times: u32,
    answer: ResponseTemplate,
}

/// How often a round speaks of one item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mentions {
    Once,
    /// Once for each thing that happened to it.
    EachTime,
}

pub(crate) struct State {
    seq: u64,
    pub(crate) folders: BTreeMap<String, Folder>,
    pub(crate) messages: BTreeMap<String, Message>,
    touches: Vec<Touch>,
    folder_touches: Vec<(u64, String)>,
    rounds: Vec<Round>,
    expired: HashMap<Option<String>, u64>,
    faults: Vec<Fault>,
    /// What it answers besides, by "METHOD /path" after `/me`: attachments, events.
    served: HashMap<String, ResponseTemplate>,
    /// Every request: its path and query.
    pub(crate) requests: Vec<(Instant, String)>,
    pub(crate) page: usize,
    /// Updates carry only what changed.
    pub(crate) partial: bool,
    /// Messages that arrive in a later round are half described too, so the engine has to fetch
    /// them.
    pub(crate) bare_arrivals: bool,
    pub(crate) mentions: Mentions,
    /// Every next link is the same one.
    pub(crate) endless: bool,
    pub(crate) delay: Duration,
    pub(crate) addresses: Value,
    /// The list of categories: id, name, colour.
    pub(crate) categories: Vec<(String, String, String)>,
    /// Where mail of these senders always goes.
    pub(crate) overrides: BTreeMap<String, String>,
    /// Every change that was asked for: its method and path.
    pub(crate) writes: Vec<String>,
    write_faults: Vec<writes::WriteFault>,
    files: files::Files,
    /// The messages deleted for good.
    pub(crate) destroyed: Vec<String>,
    /// The same, with where whoever deleted them had just been told that they are.
    pub(crate) destructions: Vec<Destruction>,
    /// Every folder each message has been in.
    pub(crate) been: HashMap<String, BTreeSet<String>>,
    /// What was last said of a message, and of a folder, and when that arrived.
    looks: HashMap<String, (Instant, String)>,
    folder_looks: HashMap<String, (Instant, FolderLook)>,
    pub(crate) by_folder: Addresses,
    /// How long the next answers about something take: what is asked, for what (part of the id), how many.
    slow: Vec<(Look, String, u32, Duration)>,
    /// What happens once something, by its id, was asked for so many times more.
    afterwards: Vec<(String, u32, Afterwards)>,
    created: u32,
    base: String,
    /// Its calendars, once a test opened them ([`State::calendar`]).
    book: Option<calendar::Book>,
    /// Its contacts, once a test opened them ([`State::contacts`]).
    address_book: Option<people::AddressBook>,
    /// The people of its organisation, once a test opened the directory ([`State::directory`]).
    people: Option<Vec<Value>>,
    /// Its rules, once a test opened them ([`State::rules`]).
    rules: Option<rules::Rules>,
}

/// The well-known folders the fake mailbox has: the name Graph knows it by, its id, its name.
const WELL_KNOWN: [(&str, &str, &str); 6] = [
    ("inbox", "f-inbox", "Inbox"),
    ("drafts", "f-drafts", "Drafts"),
    ("sentitems", "f-sent", "Sent Items"),
    ("deleteditems", "f-deleted", "Deleted Items"),
    ("junkemail", "f-junk", "Junk Email"),
    ("archive", "f-archive", "Archive"),
];

impl State {
    fn new(base: String) -> Self {
        let folders = WELL_KNOWN
            .iter()
            .map(|(_, id, name)| {
                (
                    (*id).to_owned(),
                    Folder {
                        parent: ROOT.to_owned(),
                        name: (*name).to_owned(),
                        hidden: false,
                        search: false,
                    },
                )
            })
            .collect();
        Self {
            seq: 0,
            folders,
            messages: BTreeMap::new(),
            touches: Vec::new(),
            folder_touches: Vec::new(),
            rounds: Vec::new(),
            expired: HashMap::new(),
            faults: Vec::new(),
            served: HashMap::new(),
            requests: Vec::new(),
            page: 3,
            partial: false,
            bare_arrivals: false,
            mentions: Mentions::Once,
            endless: false,
            delay: Duration::ZERO,
            addresses: json!({"mail": "me@example.com", "proxyAddresses": []}),
            categories: Vec::new(),
            overrides: BTreeMap::new(),
            writes: Vec::new(),
            write_faults: Vec::new(),
            files: files::Files::default(),
            destroyed: Vec::new(),
            destructions: Vec::new(),
            been: HashMap::new(),
            looks: HashMap::new(),
            folder_looks: HashMap::new(),
            by_folder: Addresses::ByPlace,
            slow: Vec::new(),
            afterwards: Vec::new(),
            created: 0,
            base,
            book: None,
            address_book: None,
            people: None,
            rules: None,
        }
    }

    // ----- What happens in the mailbox -----

    fn tick(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    fn touch(&mut self, folder: &str, message: &str, property: Option<&'static str>) {
        let seq = self.tick();
        self.touches.push(Touch {
            seq,
            folder: folder.to_owned(),
            message: message.to_owned(),
            property,
        });
        if property.is_none() {
            let been = self.been.entry(message.to_owned()).or_default();
            been.insert(folder.to_owned());
        }
        // Its folder's counts moved with it.
        self.folder_touches.push((seq, folder.to_owned()));
    }

    pub(crate) fn add_folder(&mut self, id: &str, parent: &str) {
        let seq = self.tick();
        self.folders.insert(
            id.to_owned(),
            Folder {
                parent: parent.to_owned(),
                name: format!("Folder {id}"),
                hidden: false,
                search: false,
            },
        );
        self.folder_touches.push((seq, id.to_owned()));
    }

    pub(crate) fn change_folder(&mut self, id: &str, change: impl FnOnce(&mut Folder)) {
        let seq = self.tick();
        if let Some(folder) = self.folders.get_mut(id) {
            change(folder);
            self.folder_touches.push((seq, id.to_owned()));
        }
    }

    /// Whether `id` is `above` or somewhere under it.
    pub(crate) fn is_under(&self, id: &str, above: &str) -> bool {
        let mut at = id.to_owned();
        for _ in 0..=self.folders.len() {
            if at == above {
                return true;
            }
            match self.folders.get(&at) {
                Some(folder) => at = folder.parent.clone(),
                None => return false,
            }
        }
        true
    }

    /// The next `times` answers about something whose id contains `part` take `delay`.
    pub(crate) fn slow(&mut self, look: Look, part: &str, times: u32, delay: Duration) {
        self.slow.push((look, part.to_owned(), times, delay));
    }

    /// `change` happens right after the mailbox was asked for `id` for the `nth` time from now.
    pub(crate) fn after_look(
        &mut self,
        id: &str,
        nth: u32,
        change: impl FnOnce(&mut Self) + Send + 'static,
    ) {
        self.afterwards.push((id.to_owned(), nth, Box::new(change)));
    }

    /// How long the answer about `id` takes.
    fn takes(&mut self, look: Look, id: &str) -> Duration {
        let slow = self.slow.iter_mut().find(|(what, part, times, _)| {
            *what == look && *times > 0 && id.contains(part.as_str())
        });
        match slow {
            Some((_, _, times, delay)) => {
                *times -= 1;
                *delay
            }
            None => self.delay,
        }
    }

    /// `id` was asked for, and is answered.
    fn looked(&mut self, id: &str) {
        for (what, left, _) in &mut self.afterwards {
            if what == id {
                *left = left.saturating_sub(1);
            }
        }
        let is_due = |(_, left, _): &(String, u32, Afterwards)| *left == 0;
        while let Some(at) = self.afterwards.iter().position(is_due) {
            let (_, _, change) = self.afterwards.remove(at);
            change(self);
        }
    }

    /// The folders `id` lies in, itself first: as last said, or else as they are.
    fn way_up(&self, id: &str) -> Vec<Step> {
        let mut way: Vec<Step> = Vec::new();
        let mut at = id.to_owned();
        while way.len() <= self.folders.len() {
            let said = self.folder_looks.get(&at);
            way.push(Step {
                folder: at.clone(),
                age: said.map(|(when, _)| when.elapsed()),
            });
            at = match (said, self.folders.get(&at)) {
                (Some((_, look)), _) => look.parent.clone(),
                (None, Some(folder)) => folder.parent.clone(),
                (None, None) => break,
            };
        }
        way
    }

    /// The same as they are.
    fn really_up(&self, id: &str) -> Vec<String> {
        let mut way = vec![id.to_owned()];
        while let Some(folder) = way.last().and_then(|at| self.folders.get(at))
            && way.len() <= self.folders.len()
        {
            way.push(folder.parent.clone());
        }
        way
    }

    /// Message `id` is deleted for good. Between the answer that says where it is and this request
    /// anything can happen; so what counts is that answer, and how old it is. It counts once: without
    /// another look nothing is known about the message any more.
    pub(super) fn destroy(&mut self, id: &str) {
        let really = self.really_up(&self.messages[id].folder);
        self.delete(id);
        let (way, age) = match self.looks.get(id) {
            Some((when, folder)) => (self.way_up(folder), when.elapsed()),
            None => (Vec::new(), Duration::MAX),
        };
        self.destroyed.push(id.to_owned());
        self.destructions.push(Destruction {
            id: id.to_owned(),
            way,
            age,
            really,
        });
    }

    /// Folder `id` is deleted for good, with whatever it was said to hold.
    pub(super) fn destroy_folder(&mut self, id: &str) {
        let look = self.folder_looks.get(id).cloned();
        let inside: Vec<(String, String)> = self
            .messages
            .iter()
            .filter(|(_, message)| self.is_under(&message.folder, id))
            .map(|(message, inside)| (message.clone(), inside.folder.clone()))
            .collect();
        let age = look
            .as_ref()
            .map_or(Duration::MAX, |(when, _)| when.elapsed());
        if look.as_ref().is_none_or(|(_, look)| !look.empty) {
            for (message, folder) in inside {
                self.destroyed.push(message.clone());
                self.destructions.push(Destruction {
                    id: message,
                    way: self.way_up(&folder),
                    age,
                    really: self.really_up(&folder),
                });
            }
        }
        let way = if look.is_some() {
            self.way_up(id)
        } else {
            Vec::new()
        };
        self.destructions.push(Destruction {
            id: id.to_owned(),
            way,
            age,
            really: self.really_up(id),
        });
        self.remove_folder(id);
    }

    fn looked_at_folder(&mut self, id: &str, arrives: Instant) {
        let look = FolderLook {
            parent: self.folders[id].parent.clone(),
            empty: !self.messages.values().any(|message| message.folder == id)
                && !self.folders.values().any(|folder| folder.parent == id),
        };
        self.folder_looks.insert(id.to_owned(), (arrives, look));
    }

    /// Something was to be deleted for good and was not: it has to be looked for again first.
    pub(super) fn forget_look(&mut self, path: &str) {
        let parts: Vec<&str> = path.split('/').collect();
        match parts.as_slice() {
            [.., "messages", id, "permanentDelete"] => drop(self.looks.remove(*id)),
            [.., "childFolders", id] => drop(self.folder_looks.remove(*id)),
            _ => {}
        }
    }

    pub(crate) fn remove_folder(&mut self, id: &str) {
        let gone: BTreeSet<String> = self
            .folders
            .keys()
            .filter(|folder| self.is_under(folder, id))
            .cloned()
            .collect();
        self.folders.retain(|folder, _| !gone.contains(folder));
        self.messages
            .retain(|_, message| !gone.contains(&message.folder));
        let seq = self.tick();
        self.folder_touches.push((seq, id.to_owned()));
    }

    pub(crate) fn add_message(&mut self, id: &str, folder: &str, received: u32) {
        self.messages.insert(
            id.to_owned(),
            Message {
                folder: folder.to_owned(),
                subject: format!("Subject {id}"),
                read: false,
                flag: "notFlagged".to_owned(),
                days: None,
                categories: Vec::new(),
                received,
                to: "me@example.com".to_owned(),
                focused: true,
                conversation: format!("c-{id}"),
                properties: serde_json::Map::new(),
                files: Vec::new(),
            },
        );
        self.touch(folder, id, None);
    }

    pub(crate) fn fill(&mut self, folder: &str, count: u32) {
        for n in 0..count {
            self.add_message(&format!("{folder}-{n:04}"), folder, n);
        }
    }

    fn change(&mut self, id: &str, property: &'static str, change: impl FnOnce(&mut Message)) {
        if let Some(message) = self.messages.get_mut(id) {
            change(message);
            let folder = message.folder.clone();
            self.touch(&folder, id, Some(property));
        }
    }

    pub(crate) fn read(&mut self, id: &str, read: bool) {
        self.change(id, "isRead", |message| message.read = read);
    }

    pub(crate) fn flag(&mut self, id: &str, flagged: bool) {
        let flag = if flagged { "flagged" } else { "notFlagged" };
        self.change(id, "flag", |message| flag.clone_into(&mut message.flag));
    }

    pub(crate) fn rename(&mut self, id: &str, subject: &str) {
        self.change(id, "subject", |message| {
            subject.clone_into(&mut message.subject);
        });
    }

    pub(crate) fn move_message(&mut self, id: &str, to: &str) {
        let Some(message) = self.messages.get_mut(id) else {
            return;
        };
        let from = std::mem::replace(&mut message.folder, to.to_owned());
        if from != to {
            self.touch(&from, id, None);
            self.touch(to, id, None);
        }
    }

    pub(crate) fn delete(&mut self, id: &str) {
        if let Some(message) = self.messages.remove(id) {
            self.touch(&message.folder, id, None);
        }
    }

    /// Every link given out so far for `folder` (`None`: the folder list) stops working.
    pub(crate) fn expire(&mut self, folder: Option<&str>) {
        let seq = self.tick();
        self.expired.insert(folder.map(str::to_owned), seq);
    }

    // ----- What goes wrong -----

    /// The next `times` requests whose path and query contain `part` are answered with `answer`.
    pub(crate) fn fail(&mut self, part: &str, times: u32, answer: ResponseTemplate) {
        self.faults.push(Fault {
            part: part.to_owned(),
            times,
            answer,
        });
    }

    /// Answers `call` ("GET /events/e") with this from now on.
    pub(crate) fn serve(&mut self, call: &str, answer: ResponseTemplate) {
        self.served.insert(call.to_owned(), answer);
    }

    pub(crate) fn heal(&mut self) {
        self.faults.clear();
        self.write_faults.clear();
        self.slow.clear();
    }

    /// How many requests had `part` in their path or query.
    pub(crate) fn asked(&self, part: &str) -> usize {
        self.requests
            .iter()
            .filter(|(_, request)| request.contains(part))
            .count()
    }

    // ----- What it answers -----

    fn message_json(&self, id: &str, only: Option<&BTreeSet<&'static str>>) -> Value {
        let message = &self.messages[id];
        let status = &message.flag;
        let mut flag = json!({"flagStatus": status});
        if let Some((start, due)) = &message.days {
            flag["startDateTime"] = start.clone();
            flag["dueDateTime"] = due.clone();
        }
        let mut whole = json!({
            "@odata.type": "#microsoft.graph.message",
            "id": id,
            "subject": message.subject,
            "bodyPreview": format!("Preview {id}"),
            "from": {"emailAddress": {"name": "Someone", "address": "someone@example.com"}},
            "sender": {"emailAddress": {"name": "Someone", "address": "someone@example.com"}},
            "toRecipients": [{"emailAddress": {"name": "", "address": message.to}}],
            "ccRecipients": [],
            "receivedDateTime": time(message.received),
            "sentDateTime": time(message.received),
            "lastModifiedDateTime": time(message.received),
            "isRead": message.read,
            "isDraft": message.folder == "f-drafts",
            "hasAttachments": message.files.iter().any(|file| file.content_id.is_none()),
            "flag": flag,
            "importance": "normal",
            "inferenceClassification": if message.focused { "focused" } else { "other" },
            "conversationId": message.conversation,
            "categories": message.categories,
            "parentFolderId": message.folder,
            "body": {"contentType": "text", "content": format!("Body of {id}")},
            "bccRecipients": [],
            "replyTo": [],
            "internetMessageHeaders": [],
        });
        for (name, value) in &message.properties {
            whole[name] = value.clone();
        }
        match only {
            None => whole,
            Some(properties) => {
                let mut part = serde_json::Map::new();
                for key in properties.iter().copied().chain(["id"]) {
                    part.insert(key.to_owned(), whole[key].clone());
                }
                Value::Object(part)
            }
        }
    }

    fn folder_json(&self, id: &str) -> Value {
        let folder = &self.folders[id];
        let inside = || {
            self.messages
                .values()
                .filter(|message| message.folder == id)
        };
        json!({
            "@odata.type": if folder.search {
                "#microsoft.graph.mailSearchFolder"
            } else {
                "#microsoft.graph.mailFolder"
            },
            "id": id,
            "displayName": folder.name,
            "parentFolderId": folder.parent,
            "childFolderCount": self.folders.values().filter(|child| child.parent == id).count(),
            "unreadItemCount": inside().filter(|message| !message.read).count(),
            "totalItemCount": inside().count(),
            "isHidden": folder.hidden,
        })
    }

    /// The item of a round as it is now; `None` for one that has nothing to say.
    fn item(&self, round: &Round, id: &str) -> Option<Value> {
        let removed = json!({"id": id, "@removed": {"reason": "deleted"}});
        let Some(folder) = &round.folder else {
            return match (self.folders.contains_key(id), round.since) {
                (true, _) => Some(self.folder_json(id)),
                (false, Some(_)) => Some(removed),
                (false, None) => None,
            };
        };
        let here = self
            .messages
            .get(id)
            .is_some_and(|message| message.folder == *folder);
        let Some(since) = round.since else {
            return here.then(|| self.message_json(id, None));
        };
        if !here {
            return Some(removed);
        }
        let news = || {
            self.touches
                .iter()
                .filter(|touch| touch.seq > since && touch.folder == *folder && touch.message == id)
        };
        let arrived = news().any(|touch| touch.property.is_none());
        if arrived && self.bare_arrivals {
            // It may have left and come back: Microsoft promises "at least the updated
            // properties", so what changed elsewhere meanwhile is said too.
            let anywhere = self.touches.iter();
            let changed = anywhere
                .filter(|touch| touch.seq > since && touch.message == id)
                .filter_map(|touch| touch.property)
                .chain(["isRead"])
                .collect();
            return Some(self.message_json(id, Some(&changed)));
        }
        if arrived || !self.partial {
            return Some(self.message_json(id, None));
        }
        let properties = news().filter_map(|touch| touch.property).collect();
        Some(self.message_json(id, Some(&properties)))
    }

    fn said<'a>(&self, ids: impl Iterator<Item = &'a String>) -> Vec<String> {
        match self.mentions {
            Mentions::Once => distinct(ids),
            Mentions::EachTime => ids.cloned().collect(),
        }
    }

    fn begin(&mut self, folder: Option<String>, since: Option<u64>) -> usize {
        let ids = match (&folder, since) {
            (None, None) => self.folders.keys().cloned().collect(),
            (None, Some(since)) => self.said(
                self.folder_touches
                    .iter()
                    .filter(|(seq, _)| *seq > since)
                    .map(|(_, id)| id),
            ),
            (Some(folder), None) => {
                let mut ids: Vec<(u32, String)> = self
                    .messages
                    .iter()
                    .filter(|(_, message)| message.folder == *folder)
                    .map(|(id, message)| (message.received, id.clone()))
                    .collect();
                ids.sort_unstable_by(|a, b| b.cmp(a));
                ids.into_iter().map(|(_, id)| id).collect()
            }
            (Some(folder), Some(since)) => self.said(
                self.touches
                    .iter()
                    .filter(|touch| touch.seq > since && touch.folder == *folder)
                    .map(|touch| &touch.message),
            ),
        };
        self.rounds.push(Round {
            folder,
            ids,
            since,
            began: self.seq,
        });
        self.rounds.len() - 1
    }

    fn delta(
        &mut self,
        path: &str,
        folder: Option<String>,
        query: &HashMap<String, String>,
    ) -> ResponseTemplate {
        if let Some(id) = &folder
            && !self.folders.contains_key(id)
        {
            return error(404, "ErrorItemNotFound");
        }
        let expired = self.expired.get(&folder).copied().unwrap_or(0);
        let number = |text: &str| text.parse::<u64>().unwrap();
        let (round, at) = if let Some(token) = query.get("$skiptoken") {
            let (round, at) = token.split_once('-').unwrap();
            let round = usize::try_from(number(round)).unwrap();
            if self.rounds[round].began < expired {
                return error(410, "syncStateNotFound");
            }
            (round, usize::try_from(number(at)).unwrap())
        } else if let Some(token) = query.get("$deltatoken") {
            let since = number(token);
            if since < expired {
                return error(410, "syncStateNotFound");
            }
            (self.begin(folder, Some(since)), 0)
        } else {
            (self.begin(folder, None), 0)
        };
        let end = at + self.page;
        let state = &self.rounds[round];
        let items: Vec<Value> = state
            .ids
            .iter()
            .skip(at)
            .take(self.page)
            .filter_map(|id| self.item(state, id))
            .collect();
        let base = &self.base;
        let mut body = json!({"value": items});
        if self.endless {
            body["@odata.nextLink"] = json!(format!("{base}{path}?$skiptoken={round}-0"));
        } else if end < state.ids.len() {
            body["@odata.nextLink"] = json!(format!("{base}{path}?$skiptoken={round}-{end}"));
        } else {
            body["@odata.deltaLink"] = json!(format!("{base}{path}?$deltatoken={}", state.began));
        }
        ResponseTemplate::new(200).set_body_json(body)
    }

    fn answer(&mut self, request: &Request) -> ResponseTemplate {
        let path = request.url.path().to_owned();
        let query: HashMap<String, String> = request.url.query_pairs().into_owned().collect();
        let asked = format!("{path}?{}", request.url.query().unwrap_or_default());
        self.requests.push((Instant::now(), asked.clone()));
        if let Some(fault) = self
            .faults
            .iter_mut()
            .find(|fault| fault.times > 0 && asked.contains(&fault.part))
        {
            fault.times -= 1;
            let answer = fault.answer.clone();
            self.turned_away(request);
            return answer;
        }
        let call = path.replace("%24", "$");
        let call = format!("{} {}", request.method, call.trim_start_matches("/v1.0/me"));
        if let Some(answer) = self.served.get(&call) {
            return answer.clone().set_delay(self.delay);
        }
        if let Some(session) = path.strip_prefix("/v1.0/upload/") {
            return self.upload(session, request);
        }
        if let Some(answer) = self.answer_people(request, &path, &query) {
            return answer.set_delay(self.delay);
        }
        if let Some(answer) = self.answer_rules(request, &path) {
            return answer.set_delay(self.delay);
        }
        if let Some(answer) = self.answer_calendar(request, &path, &query) {
            return answer.set_delay(self.delay);
        }
        if request.method != wiremock::http::Method::GET {
            return self.answer_write(request).set_delay(self.delay);
        }
        let me = path.strip_prefix("/v1.0/me").unwrap();
        let parts: Vec<&str> = me.split('/').skip(1).collect();
        let answer = match parts.as_slice() {
            [] => ResponseTemplate::new(200).set_body_json(&self.addresses),
            ["mailFolders", "delta"] => self.delta(&format!("/me{me}"), None, &query),
            ["mailFolders", id, "messages", "delta"] => {
                self.delta(&format!("/me{me}"), Some((*id).to_owned()), &query)
            }
            ["mailFolders", id] => {
                let id = WELL_KNOWN
                    .iter()
                    .find(|(name, ..)| name == id)
                    .map_or(*id, |(_, id, _)| *id);
                if self.folders.contains_key(id) {
                    let delay = self.takes(Look::Folder, id);
                    self.looked_at_folder(id, Instant::now() + delay);
                    let answer = ResponseTemplate::new(200).set_body_json(self.folder_json(id));
                    self.looked(id);
                    return answer.set_delay(delay);
                }
                error(404, "ErrorItemNotFound")
            }
            ["outlook", "masterCategories"] => {
                let list: Vec<Value> = self
                    .categories
                    .iter()
                    .map(|(id, ..)| self.category_json(id))
                    .collect();
                ResponseTemplate::new(200).set_body_json(json!({ "value": list }))
            }
            ["inferenceClassification", "overrides"] => {
                let list: Vec<Value> = self
                    .overrides
                    .keys()
                    .map(|address| self.override_json(address))
                    .collect();
                ResponseTemplate::new(200).set_body_json(json!({ "value": list }))
            }
            ["messages"] => {
                let filter = query.get("$filter").map_or("", String::as_str);
                ResponseTemplate::new(200).set_body_json(self.drafts_with(filter))
            }
            ["messages", id] if self.messages.contains_key(*id) => {
                let folder = self.messages[*id].folder.clone();
                let delay = self.takes(Look::Message, id);
                self.looks
                    .insert((*id).to_owned(), (Instant::now() + delay, folder));
                let answer = ResponseTemplate::new(200).set_body_json(self.message_json(id, None));
                self.looked(id);
                return answer.set_delay(delay);
            }
            ["messages", id, "attachments"] if self.messages.contains_key(*id) => {
                ResponseTemplate::new(200).set_body_json(self.files_json(id))
            }
            ["messages", id, "attachments", file, "$value" | "%24value"]
                if self.messages.contains_key(*id) =>
            {
                self.file_content(id, file)
            }
            _ => error(404, "ErrorItemNotFound"),
        };
        answer.set_delay(self.delay)
    }
}

fn distinct<'a>(ids: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    ids.filter(|id| seen.insert((*id).clone()))
        .cloned()
        .collect()
}

/// `seconds` after 2026-01-01, as Graph writes it.
fn time(seconds: u32) -> String {
    let (day, second) = (seconds / 86_400, seconds % 86_400);
    format!(
        "2026-01-{:02}T{:02}:{:02}:{:02}Z",
        day + 1,
        second / 3600,
        second / 60 % 60,
        second % 60
    )
}

/// One of Graph's error answers.
pub(crate) fn error(status: u16, code: &str) -> ResponseTemplate {
    ResponseTemplate::new(status)
        .set_body_json(json!({"error": {"code": code, "message": "A made-up message."}}))
}

struct Answers(Arc<Mutex<State>>);

impl Respond for Answers {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        self.0.lock().unwrap().answer(request)
    }
}

/// The fake mailbox and its server.
pub(crate) struct FakeGraph {
    server: MockServer,
    state: Arc<Mutex<State>>,
}

impl FakeGraph {
    pub(crate) async fn start() -> Self {
        let server = MockServer::start().await;
        let state = Arc::new(Mutex::new(State::new(format!("{}/v1.0", server.uri()))));
        Mock::given(matchers::path_regex("^/v1\\.0/"))
            .respond_with(Answers(Arc::clone(&state)))
            .mount(&server)
            .await;
        Self { server, state }
    }

    /// The server, for whoever fakes more than Graph on it.
    pub(crate) fn server(&self) -> &MockServer {
        &self.server
    }

    /// The mailbox, to change it or to look at what was asked. Not across an `await`.
    pub(crate) fn mailbox(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// A client configuration for it: two quick retries, and waits of at most a tenth of a
    /// second sat through.
    pub(crate) fn config(&self) -> GraphConfig {
        let base = url::Url::parse(&format!("{}/v1.0", self.server.uri())).unwrap();
        GraphConfig::default()
            .with_endpoint(GraphEndpoint::at(base).unwrap())
            .with_retry(RetryPolicy::new(
                1,
                Duration::from_millis(5),
                Duration::from_millis(100),
            ))
            .with_timeouts(Duration::from_secs(5), Duration::from_secs(20))
    }
}

/// An access token source that always has one, unless told otherwise.
#[derive(Default)]
pub(crate) struct FakeTokens {
    pub(crate) problem: Mutex<Option<TokenProblem>>,
}

impl AccessTokens for FakeTokens {
    fn access_token(&self) -> impl Future<Output = Result<AccessToken, TokenUnavailable>> + Send {
        std::future::ready(match *self.problem.lock().unwrap() {
            Some(problem) => Err(TokenUnavailable::bare(problem)),
            None => Ok(AccessToken::new(
                "fake-token".to_owned(),
                SystemTime::now() + Duration::from_secs(3600),
            )),
        })
    }

    fn reject(&self, _refused: &AccessToken) -> impl Future<Output = ()> + Send {
        std::future::ready(())
    }
}
