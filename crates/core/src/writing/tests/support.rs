//! A mailbox that behaves as Microsoft Graph's does, as far as writing needs it, and can fail or
//! stop answering at any request; and a bench that runs the hub against it.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use my_mail_auth::AccessToken;
use my_mail_graph::{
    AccessTokens, GraphConfig, GraphEndpoint, RetryPolicy, TokenProblem, TokenUnavailable,
};
use my_mail_model::{
    AccountId, AppRegistration, ClaimedAddress, Classification, DeltaCursor, DisplayName,
    FlagStatus, FolderId, FolderName, FolderRole, IdentityKey, Importance, Mailbox as Person,
    MessageId, NewAccount, Preview, RemoteFolder, RemoteMessage, Subject, Timestamp,
};
use my_mail_store::{FolderChange, FolderPage, MessageChange, MessagePage, Store};
use my_mail_sync::Connectivity;
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate, matchers};

use super::super::*;
use crate::{Event, Events};

pub(super) const PATIENCE: Duration = Duration::from_secs(20);

pub(super) const PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0,
    8, 0, 0, 0, 8, 8, 6, 0, 0, 0, 0, 0, 0, 0,
];

// ----- The mailbox -----

#[derive(Debug, Clone, Default)]
pub(super) struct Attached {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) content_id: Option<String>,
    pub(super) bytes: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub(super) struct Mail {
    pub(super) id: String,
    pub(super) subject: String,
    pub(super) html: String,
    pub(super) to: Vec<String>,
    pub(super) cc: Vec<String>,
    pub(super) bcc: Vec<String>,
    pub(super) is_draft: bool,
    pub(super) is_deleted: bool,
    /// Another folder than Drafts or Deleted Items.
    pub(super) folder: Option<&'static str>,
    /// Another device changed something else than the text; [`Graph::elsewhere`] gives it a new date.
    pub(super) touched: bool,
    /// Deleted for good: the server knows nothing of it.
    pub(super) is_gone: bool,
    /// What it answers.
    pub(super) answers: Option<String>,
    key: Option<String>,
    modified: u64,
    pub(super) files: Vec<Attached>,
    /// What another device did that no request has asked for since.
    unseen: Unseen,
}

/// Graph has no "only if unchanged", so what another device does between my-mail's last look and the
/// write right after it is not seen. This tells that gap from any other: a request that takes its time in
/// between makes the change one that has to be seen.
#[derive(Debug, Clone, Copy, Default)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
struct Unseen {
    text: bool,
    files: bool,
    sending: bool,
    /// Something else was asked for since.
    is_late: bool,
}

/// What became of the messages, for a test that looks at all of it in the end.
#[derive(Debug, Clone, Default)]
pub(super) struct Record {
    /// The messages that were sent, by my-mail or not, as they were at that moment.
    pub(super) went: Vec<(bool, Mail)>,
    /// Texts and names of files that were changed in the gap that cannot be closed ([`Unseen`]).
    pub(super) excused: Vec<String>,
    /// The messages my-mail moved to Deleted Items.
    pub(super) moved: Vec<String>,
}

/// What another device does to a message.
pub(super) type Change = fn(&mut Mail);

/// How a request goes wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fault {
    /// It is done, and the answer does not say so.
    Lost,
    /// It is not done, and the answer does not say so either.
    NotDone,
    /// It is refused with this status and code.
    Refused(u16, &'static str),
    /// It is done, and nothing is answered; [`Graph::struck`] says so.
    DoneAndSilent,
    /// It is not done, nothing is answered; [`Graph::struck`] says so.
    Silent,
}

#[derive(Default)]
struct Served {
    mails: BTreeMap<String, Mail>,
    /// What was sent, as it was at that moment.
    sent: Vec<Mail>,
    last: u64,
    sessions: BTreeMap<String, (String, Value)>,
    asked: Vec<String>,
    record: Record,
    /// The next request with this in it goes wrong this way.
    faults: Vec<(String, Fault)>,
    /// What happens elsewhere just before the next request with this in it is answered.
    meanwhile: Option<(String, Change)>,
    /// The same just after one was answered, however it went.
    afterwards: Option<(String, Change)>,
    /// Once a request with the first in it was answered, the next one with the second goes wrong.
    faults_after: Option<(String, String, Fault)>,
    /// Uploads in ranges name the attachment by another id than the list does.
    strange_ids: bool,
    /// Requests with this in them are answered this much later, with how it was when they came.
    slow: Option<(String, Duration)>,
    /// The requests that got no answer and that no test has waited for yet.
    struck: Vec<String>,
    /// The request with this number does.
    fault_at: Option<(usize, Fault)>,
}

#[derive(Clone, Default)]
pub(super) struct Graph {
    served: Arc<Mutex<Served>>,
    address: Arc<Mutex<String>>,
}

fn error(status: u16, code: &str) -> ResponseTemplate {
    ResponseTemplate::new(status)
        .set_body_json(json!({"error": {"code": code, "message": "Synthetic."}}))
}

fn people(list: &[String]) -> Value {
    list.iter()
        .map(|address| json!({"emailAddress": {"name": "", "address": address}}))
        .collect()
}

fn addresses(list: &Value) -> Vec<String> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|one| one["emailAddress"]["address"].as_str().map(str::to_owned))
        .collect()
}

impl Mail {
    fn json(&self) -> Value {
        json!({
            "id": self.id, "subject": self.subject, "isDraft": self.is_draft, "isRead": true,
            "hasAttachments": self.files.iter().any(|file| file.content_id.is_none()),
            "toRecipients": people(&self.to), "ccRecipients": people(&self.cc),
            "parentFolderId": self.folder.unwrap_or(
                if self.is_deleted { "deleted-items" } else { "drafts" }
            ),
            "bccRecipients": people(&self.bcc), "replyTo": [], "importance": "normal",
            "lastModifiedDateTime": format!("2026-01-01T00:{:02}:{:02}Z",
                self.modified / 60, self.modified % 60),
            "body": {"contentType": "html", "content": self.html},
            "webLink": "https://outlook.example.com/x",
        })
    }

    fn write(&mut self, body: &Value) {
        if let Some(subject) = body["subject"].as_str() {
            subject.clone_into(&mut self.subject);
        }
        if let Some(html) = body["body"]["content"].as_str() {
            html.clone_into(&mut self.html);
        }
        if !body["toRecipients"].is_null() {
            self.to = addresses(&body["toRecipients"]);
            self.cc = addresses(&body["ccRecipients"]);
            self.bcc = addresses(&body["bccRecipients"]);
        }
    }
}

impl Served {
    fn next(&mut self, what: &str) -> String {
        self.last += 1;
        format!("{what}{}", self.last)
    }

    fn attach(
        &mut self,
        mail: &str,
        name: &str,
        content_id: Option<&str>,
        bytes: Vec<u8>,
    ) -> String {
        let id = self.next("a");
        let last = self.last;
        if let Some(mail) = self.mails.get_mut(mail) {
            mail.modified = last;
            mail.files.push(Attached {
                id: id.clone(),
                name: name.to_owned(),
                content_id: content_id.map(str::to_owned),
                bytes,
            });
        }
        id
    }

    fn answer(
        &mut self,
        method: &str,
        path: &str,
        request: &Request,
        address: &str,
    ) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        let ok = |json: Value| ResponseTemplate::new(200).set_body_json(json);
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        if let ("PUT", ["session", session]) = (method, parts.as_slice()) {
            let Some((mail, item)) = self.sessions.remove(*session) else {
                return error(404, "ErrorItemNotFound");
            };
            let range = request.headers["content-range"]
                .to_str()
                .unwrap()
                .to_owned();
            let (start, size) = {
                let (range, size) = range.trim_start_matches("bytes ").split_once('/').unwrap();
                (range.split_once('-').unwrap().0.to_owned(), size.to_owned())
            };
            let start = start.parse::<u64>().unwrap();
            let end = start + request.body.len() as u64;
            if start != item["received"].as_u64().unwrap_or_default() {
                // Only the range that comes next is taken; one that is here already is not.
                self.sessions.insert((*session).to_owned(), (mail, item));
                return error(416, "ErrorInvalidRange");
            }
            let mut so_far = item["so_far"].as_str().unwrap_or_default().to_owned();
            so_far.push_str(&BASE64_STANDARD.encode(&request.body));
            so_far.push(' ');
            if end.to_string() != size {
                let mut item = item;
                item["so_far"] = json!(so_far);
                item["received"] = json!(end);
                self.sessions.insert((*session).to_owned(), (mail, item));
                return ok(json!({"nextExpectedRanges": [end.to_string()]}));
            }
            let bytes = so_far
                .split_whitespace()
                .flat_map(|part| BASE64_STANDARD.decode(part).unwrap())
                .collect();
            let name = item["name"].as_str().unwrap().to_owned();
            let mut id = self.attach(&mail, &name, item["contentId"].as_str(), bytes);
            if self.strange_ids {
                id.insert_str(0, "other-form-");
            }
            let location = format!("{address}/v1.0/me/messages('{mail}')/attachments('{id}')");
            return ResponseTemplate::new(201).insert_header("Location", location);
        }
        if let ("GET", ["mailFolders", id]) = (method, parts.as_slice()) {
            // By name, and as a tree below "root", which is no folder of the list.
            let (id, parent) = match *id {
                "deleteditems" | "deleted-items" => ("deleted-items", "root"),
                "recoverableitemsdeletions" => ("recoverable", "hidden"),
                "drafts" => ("drafts", "root"),
                "old-drafts" => ("old-drafts", "deleted-items"),
                _ => return error(404, "ErrorItemNotFound"),
            };
            return ok(json!({
                "id": id, "displayName": "Synthetic", "parentFolderId": parent,
                "childFolderCount": 0, "unreadItemCount": 0, "totalItemCount": 0, "isHidden": false,
            }));
        }
        let ["messages", rest @ ..] = parts.as_slice() else {
            return error(404, "ErrorItemNotFound");
        };
        match (method, rest) {
            ("POST", []) => {
                let id = self.next("m");
                let mut mail = Mail {
                    id: id.clone(),
                    is_draft: true,
                    modified: self.last,
                    key: body["singleValueExtendedProperties"][0]["value"]
                        .as_str()
                        .map(str::to_owned),
                    ..Mail::default()
                };
                mail.write(&body);
                let json = mail.json();
                self.mails.insert(id, mail);
                ResponseTemplate::new(201).set_body_json(json)
            }
            ("GET", []) => {
                let query: String = request.url.query_pairs().map(|(_, value)| value).collect();
                let found: Vec<Value> = self
                    .mails
                    .values()
                    .filter(|mail| mail.key.as_ref().is_some_and(|key| query.contains(key)))
                    .map(Mail::json)
                    .collect();
                ok(json!({"value": found}))
            }
            (_, [id, rest @ ..]) => {
                let id = (*id).to_owned();
                if self.mails.get(&id).is_none_or(|mail| mail.is_gone) {
                    return error(404, "ErrorItemNotFound");
                }
                self.about(method, &id, rest, &body, (request, address))
            }
            _ => error(405, "Synthetic"),
        }
    }

    /// Keeps [`Unseen`], and notes what this request does without anybody having seen it.
    fn note_gap(&mut self, method: &str, id: &str, rest: &[&str], request: &Request) {
        let mail = self.mails.get_mut(id).unwrap();
        let unseen = mail.unseen;
        match (method, rest) {
            ("GET", []) => {
                let asked: String = request.url.query_pairs().map(|(_, value)| value).collect();
                let asks = |what| asked.split(',').any(|one| one == what);
                mail.unseen.text &= !asks("body");
                mail.unseen.sending &= !asks("isDraft");
            }
            ("GET", ["attachments"]) => mail.unseen.files = false,
            ("GET" | "DELETE", _) => mail.unseen.is_late = true,
            _ => {}
        }
        if !(mail.unseen.text || mail.unseen.files || mail.unseen.sending) {
            mail.unseen.is_late = false;
        }
        // What is written, sent or thrown away now, or added to and taken from it.
        let (text, files) = match (method, rest) {
            ("PATCH", []) => (unseen.text, false),
            ("POST", ["send" | "move"]) => (unseen.text, unseen.files),
            ("POST" | "DELETE", ["attachments", ..]) => (false, unseen.sending),
            _ => (false, false),
        };
        if !unseen.is_late {
            let texts = text.then(|| mail.html.clone());
            let names = mail.files.iter().filter(|_| files);
            let names = names.map(|file| file.name.clone());
            self.record.excused.extend(texts.into_iter().chain(names));
            if unseen.sending {
                self.record.excused.push(id.to_owned());
            }
        }
    }

    fn about(
        &mut self,
        method: &str,
        id: &str,
        rest: &[&str],
        body: &Value,
        (request, address): (&Request, &str),
    ) -> ResponseTemplate {
        let ok = |json: Value| ResponseTemplate::new(200).set_body_json(json);
        self.last += 1;
        let last = self.last;
        self.note_gap(method, id, rest, request);
        let mail = self.mails.get_mut(id).unwrap();
        match (method, rest) {
            ("GET", []) => ok(mail.json()),
            ("PATCH", []) => {
                mail.write(body);
                mail.modified = last;
                ok(mail.json())
            }
            ("POST", ["send"]) => {
                if !mail.is_draft {
                    return error(400, "ErrorInvalidOperation");
                }
                mail.is_draft = false;
                let sent = mail.clone();
                self.record.went.push((true, sent.clone()));
                self.sent.push(sent);
                ResponseTemplate::new(202)
            }
            ("POST", ["move"]) => {
                mail.is_deleted = true;
                self.record.moved.push(id.to_owned());
                ok(mail.json())
            }
            ("POST", [verb @ ("createReply" | "createReplyAll" | "createForward")]) => {
                let answer = Mail {
                    subject: format!("RE: {}", mail.subject),
                    html: "<p>Exchange's own quote</p>".to_owned(),
                    is_draft: true,
                    answers: Some(id.to_owned()),
                    files: if *verb == "createForward" {
                        mail.files.clone()
                    } else {
                        Vec::new()
                    },
                    ..Mail::default()
                };
                let new = self.next("m");
                let mut answer = Mail {
                    id: new.clone(),
                    modified: self.last,
                    ..answer
                };
                for file in &mut answer.files {
                    file.id = self.next("a");
                }
                let json = answer.json();
                self.mails.insert(new, answer);
                ResponseTemplate::new(201).set_body_json(json)
            }
            ("GET", ["attachments"]) => {
                let files: Vec<Value> = mail
                    .files
                    .iter()
                    .map(|file| {
                        json!({
                            "@odata.type": "#microsoft.graph.fileAttachment", "id": file.id,
                            "name": file.name, "contentType": "application/octet-stream",
                            "size": file.bytes.len() + 90, "isInline": file.content_id.is_some(),
                            "contentId": file.content_id,
                        })
                    })
                    .collect();
                ok(json!({"value": files}))
            }
            ("POST", ["attachments"]) => {
                let bytes = BASE64_STANDARD
                    .decode(body["contentBytes"].as_str().unwrap())
                    .unwrap();
                let name = body["name"].as_str().unwrap().to_owned();
                let new = self.attach(id, &name, body["contentId"].as_str(), bytes);
                ResponseTemplate::new(201).set_body_json(json!({
                    "@odata.type": "#microsoft.graph.fileAttachment", "id": new, "name": name,
                }))
            }
            ("POST", ["attachments", "createUploadSession"]) => {
                let session = self.next("s");
                let item = body["AttachmentItem"].clone();
                self.sessions.insert(session.clone(), (id.to_owned(), item));
                ResponseTemplate::new(201)
                    .set_body_json(json!({"uploadUrl": format!("{address}/session/{session}")}))
            }
            ("DELETE", ["attachments", file]) => {
                mail.files.retain(|one| one.id != *file);
                mail.modified = last;
                ResponseTemplate::new(204)
            }
            ("GET", ["attachments", file, "$value"]) => {
                match mail.files.iter().find(|one| one.id == *file) {
                    Some(file) => ResponseTemplate::new(200)
                        .set_body_raw(file.bytes.clone(), "application/octet-stream"),
                    None => error(404, "ErrorItemNotFound"),
                }
            }
            _ => error(405, "Synthetic"),
        }
    }
}

impl Respond for Graph {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let path = request.url.path().trim_start_matches("/v1.0/me");
        let path = path.replace("%24", "$");
        let method = request.method.to_string();
        let address = self.address.lock().unwrap().clone();
        let mut served = self.served.lock().unwrap();
        let line = format!("{method} {path}");
        let number = served.asked.len();
        served.asked.push(line.clone());
        if let Some((_, change)) = served.meanwhile.take_if(|(what, _)| line.contains(&*what)) {
            served.mails.values_mut().for_each(change);
        }
        let at_number = served
            .fault_at
            .filter(|(at, _)| *at == number)
            .map(|(_, fault)| fault);
        let by_name = served
            .faults
            .iter()
            .position(|(what, _)| line.contains(what));
        let fault = at_number.or_else(|| by_name.map(|at| served.faults.remove(at).1));
        let never = || ResponseTemplate::new(200).set_delay(Duration::from_secs(600));
        let answer = match fault {
            None => {
                let answer = served.answer(&method, &path, request, &address);
                match &served.slow {
                    Some((what, wait)) if line.contains(what) => answer.set_delay(*wait),
                    _ => answer,
                }
            }
            Some(Fault::Lost) => {
                served.answer(&method, &path, request, &address);
                error(503, "ServiceUnavailable")
            }
            Some(Fault::NotDone) => error(503, "ServiceUnavailable"),
            Some(Fault::Refused(status, code)) => error(status, code),
            Some(Fault::DoneAndSilent) => {
                served.answer(&method, &path, request, &address);
                served.struck.push(line.clone());
                never()
            }
            Some(Fault::Silent) => {
                served.struck.push(line.clone());
                never()
            }
        };
        if let Some((_, change)) = served.afterwards.take_if(|(what, _)| line.contains(&*what)) {
            served.mails.values_mut().for_each(change);
        }
        let after = served
            .faults_after
            .take_if(|(first, ..)| line.contains(&*first));
        if let Some((_, what, fault)) = after {
            // The client asks a second time by itself.
            served.faults.extend([(what.clone(), fault), (what, fault)]);
        }
        answer
    }
}

impl Graph {
    pub(super) fn fail(&self, what: &str, fault: Fault) {
        self.served
            .lock()
            .unwrap()
            .faults
            .push((what.to_owned(), fault));
    }

    /// Another device changes every message just before the next request with `what` in it is answered.
    pub(super) fn before(&self, what: &str, change: Change) {
        self.served.lock().unwrap().meanwhile = Some((what.to_owned(), change));
    }

    /// Another device changes every message just after the next request with `what` in it was answered.
    pub(super) fn after(&self, what: &str, change: Change) {
        self.served.lock().unwrap().afterwards = Some((what.to_owned(), change));
    }

    /// Once a request with `first` in it was answered, the next one with `what` in it goes wrong, and so does
    /// the client's own repetition.
    pub(super) fn fail_after(&self, first: &str, what: &str, fault: Fault) {
        self.served.lock().unwrap().faults_after = Some((first.to_owned(), what.to_owned(), fault));
    }

    pub(super) fn strange_ids(&self) {
        self.served.lock().unwrap().strange_ids = true;
    }

    pub(super) fn slow(&self, what: &str, wait: Duration) {
        self.served.lock().unwrap().slow = Some((what.to_owned(), wait));
    }

    /// Nothing that has not gone wrong yet does.
    pub(super) fn forgive(&self) {
        self.served.lock().unwrap().faults.clear();
    }

    /// The request with this number, from 0, goes wrong.
    pub(super) fn fail_at(&self, number: Option<usize>, fault: Fault) {
        self.served.lock().unwrap().fault_at = number.map(|number| (number, fault));
    }

    /// Waits until a request with `what` in it got no answer. It is named, so that one which was struck
    /// earlier is not taken for it.
    pub(super) async fn struck(&self, what: &str) {
        let end = tokio::time::Instant::now() + PATIENCE;
        loop {
            {
                let mut served = self.served.lock().unwrap();
                if let Some(at) = served.struck.iter().position(|line| line.contains(what)) {
                    served.struck.remove(at);
                    return;
                }
                let asked = &served.asked;
                let now = tokio::time::Instant::now();
                assert!(now < end, "{what} was not asked for: {asked:#?}");
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    pub(super) fn sent(&self) -> Vec<Mail> {
        self.served.lock().unwrap().sent.clone()
    }

    /// Every message, thrown away ones too.
    pub(super) fn mails(&self) -> Vec<Mail> {
        self.served
            .lock()
            .unwrap()
            .mails
            .values()
            .cloned()
            .collect()
    }

    /// The drafts in Drafts.
    pub(super) fn drafts(&self) -> Vec<Mail> {
        let mut mails = self.mails();
        mails.retain(|mail| mail.is_draft && !mail.is_deleted && !mail.is_gone);
        mails
    }

    pub(super) fn asked(&self) -> Vec<String> {
        self.served.lock().unwrap().asked.clone()
    }

    pub(super) fn count(&self, what: &str) -> usize {
        self.asked()
            .iter()
            .filter(|line| line.contains(what))
            .count()
    }

    /// Changes something as another device would.
    pub(super) fn elsewhere(&self, change: impl FnOnce(&mut BTreeMap<String, Mail>)) {
        let mut served = self.served.lock().unwrap();
        served.last += 1;
        let last = served.last;
        let served = &mut *served;
        let before: Vec<Mail> = served.mails.values().cloned().collect();
        change(&mut served.mails);
        for was in before {
            let Some(mail) = served.mails.get_mut(&was.id) else {
                continue;
            };
            if mail.html != was.html || mail.touched {
                mail.touched = false;
                mail.modified = last;
            }
            let sending = was.is_draft && !mail.is_draft;
            mail.unseen.text |= mail.html != was.html;
            mail.unseen.files |= mail.files.len() != was.files.len();
            mail.unseen.sending |= sending;
            if sending {
                served.record.went.push((false, mail.clone()));
            }
        }
    }

    pub(super) fn record(&self) -> Record {
        self.served.lock().unwrap().record.clone()
    }

    /// Nothing goes wrong or takes long any more.
    pub(super) fn heal(&self) {
        let mut served = self.served.lock().unwrap();
        served.faults.clear();
        served.slow = None;
    }

    pub(super) fn put(&self, id: &str, html: &str, is_draft: bool, files: &[(&str, &[u8])]) {
        let mut served = self.served.lock().unwrap();
        let mail = Mail {
            id: id.to_owned(),
            subject: "Plans".to_owned(),
            html: html.to_owned(),
            to: vec!["priya@example.com".to_owned()],
            is_draft,
            ..Mail::default()
        };
        served.mails.insert(id.to_owned(), mail);
        for (name, bytes) in files {
            served.attach(id, name, None, bytes.to_vec());
        }
    }
}

// ----- The account -----

/// A mailbox's token source, which can be told to fail and notes when its sign-in is refused.
#[derive(Clone, Default)]
pub(super) struct Tokens {
    pub(super) problem: Arc<Mutex<Option<TokenProblem>>>,
    pub(super) refused: Arc<Mutex<u32>>,
    gate: Arc<Mutex<Option<Arc<Gate>>>>,
}

/// Holds the next request that asks for a token until it is opened.
#[derive(Default)]
pub(super) struct Gate {
    reached: Notify,
    opened: Notify,
}

impl Gate {
    pub(super) async fn reached(&self) {
        let reached = tokio::time::timeout(PATIENCE, self.reached.notified());
        reached.await.expect("something is asked for");
    }

    pub(super) fn open(&self) {
        self.opened.notify_one();
    }
}

impl Tokens {
    pub(super) fn problem(&self, problem: Option<TokenProblem>) {
        *self.problem.lock().unwrap() = problem;
    }

    pub(super) fn hold_next(&self) -> Arc<Gate> {
        let gate = Arc::<Gate>::default();
        *self.gate.lock().unwrap() = Some(Arc::clone(&gate));
        gate
    }
}

impl AccessTokens for Tokens {
    fn access_token(&self) -> impl Future<Output = Result<AccessToken, TokenUnavailable>> + Send {
        let problem = *self.problem.lock().unwrap();
        let gate = self.gate.lock().unwrap().take();
        async move {
            if let Some(gate) = gate {
                gate.reached.notify_one();
                gate.opened.notified().await;
            }
            match problem {
                Some(problem) => Err(TokenUnavailable::bare(problem)),
                None => Ok(AccessToken::new(
                    "fake-token".to_owned(),
                    SystemTime::now() + Duration::from_secs(3600),
                )),
            }
        }
    }

    fn reject(&self, _refused: &AccessToken) -> impl Future<Output = ()> + Send {
        std::future::ready(())
    }
}

impl Mailbox for Tokens {
    fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.problem, &other.problem)
    }

    fn refused(&self, _claims: Option<String>) {
        *self.refused.lock().unwrap() += 1;
    }
}

pub(super) async fn add_account(store: &Store, n: u8) -> AccountId {
    let guid = |tail: u8| format!("00000000-0000-4000-8000-0000000000{tail:02x}");
    let new = NewAccount {
        identity: IdentityKey {
            tenant_id: guid(0xaa).parse().unwrap(),
            object_id: guid(n).parse().unwrap(),
        },
        address: format!("me{n}@example.com").parse().unwrap(),
        display_name: DisplayName::new("Test Person"),
        registration: AppRegistration::MyMail,
    };
    store.add_account(new).await.unwrap().id
}

async fn add_folder(store: &Store, account: AccountId) -> FolderId {
    let page = FolderPage {
        changes: vec![FolderChange::Upsert(RemoteFolder {
            server_id: format!("inbox-{account}").parse().unwrap(),
            parent: None,
            name: FolderName::new("Inbox"),
            role: FolderRole::Inbox,
            unread: 0,
            total: 0,
            hidden: false,
        })],
        cursor: DeltaCursor::Next("folders".parse().unwrap()),
    };
    let added = store.apply_folder_page(account, page).await.unwrap().added;
    if let Some(id) = added.first() {
        return *id;
    }
    // It was there already.
    let folders = store.folders(account).await.unwrap();
    let inbox = folders.iter().find(|one| one.role == FolderRole::Inbox);
    inbox.unwrap().id
}

/// The folders of an account around Drafts and Deleted Items, as [`Graph`] has them.
async fn add_folders(store: &Store, account: AccountId) {
    let folder = |id: &str, parent: &str, role| {
        FolderChange::Upsert(RemoteFolder {
            server_id: id.parse().unwrap(),
            parent: Some(parent.parse().unwrap()),
            name: FolderName::new(id),
            role,
            unread: 0,
            total: 0,
            hidden: false,
        })
    };
    let page = FolderPage {
        changes: vec![
            folder("drafts", "root", FolderRole::Drafts),
            folder("deleted-items", "root", FolderRole::DeletedItems),
            folder("old-drafts", "deleted-items", FolderRole::Regular),
        ],
        cursor: DeltaCursor::Next("folders".parse().unwrap()),
    };
    store.apply_folder_page(account, page).await.unwrap();
}

pub(super) fn person(name: &str, address: &str) -> Person {
    Person {
        name: DisplayName::new(name),
        address: ClaimedAddress::new(address),
    }
}

// ----- The bench -----

pub(super) struct Bench {
    pub(super) graph: Graph,
    server: MockServer,
    pub(super) store: Store,
    pub(super) mailboxes: watch::Sender<Mailboxes<Tokens>>,
    pub(super) network: watch::Sender<Connectivity>,
    pub(super) settings: watch::Sender<Settings>,
    /// What the mail hub is told.
    pub(super) mail: mpsc::UnboundedReceiver<crate::mail::Input>,
    tell_mail: mpsc::UnboundedSender<crate::mail::Input>,
    pub(super) inputs: mpsc::UnboundedSender<Input>,
    pub(super) events: Events,
    hub: JoinHandle<()>,
    pub(super) config: WritingConfig,
    composes: u64,
    /// Everything that was told and not asked for by a test.
    pub(super) heard: Vec<WritingEvent>,
    pub(super) dir: tempfile::TempDir,
}

fn quick() -> WritingConfig {
    WritingConfig {
        save_after: Duration::from_millis(20),
        save_at_least: Duration::from_millis(200),
        text_patience: Duration::from_millis(500),
        retry_after: Duration::from_millis(100),
        pauses: [Duration::from_millis(50); 4],
        undo_discard: Duration::from_millis(300),
        send_patience: Duration::from_millis(100),
        quit_patience: Duration::from_secs(2),
    }
}

/// The next bench of a test may get the same server: nothing of this one may go on asking it.
impl Drop for Bench {
    fn drop(&mut self) {
        self.hub.abort();
    }
}

impl Bench {
    /// A bench without the time to undo a sending.
    pub(super) async fn new() -> Self {
        let graph = Graph::default();
        let server = MockServer::start().await;
        *graph.address.lock().unwrap() = server.uri();
        Mock::given(matchers::any())
            .respond_with(graph.clone())
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("data")).await.unwrap();
        let first = add_account(&store, 1).await;
        let mailboxes = watch::Sender::new(vec![(first, Tokens::default())]);
        let network = watch::Sender::new(Connectivity::Online);
        let settings = watch::Sender::new(Settings {
            undo_send: UndoWindow::Off,
            ..Settings::default()
        });
        let config = quick();
        let follow = (&mailboxes, &network, &settings);
        let (tell_mail, mail) = mpsc::unbounded_channel();
        let (inputs, events, hub) = start(&config, &store, &server, follow, tell_mail.clone());
        Self {
            graph,
            server,
            store,
            mailboxes,
            network,
            settings,
            mail,
            tell_mail,
            inputs,
            events,
            hub,
            config,
            composes: 0,
            heard: Vec::new(),
            dir,
        }
    }

    /// Starts another hub over the same store.
    pub(super) fn start(&mut self) {
        let follow = (&self.mailboxes, &self.network, &self.settings);
        let (inputs, events, hub) = start(
            &self.config,
            &self.store,
            &self.server,
            follow,
            self.tell_mail.clone(),
        );
        (self.inputs, self.events, self.hub) = (inputs, events, hub);
    }

    /// Ends the hub as quitting does. Requests without an answer end after a minute, so this also says
    /// that they are not waited for.
    pub(super) async fn stop(&mut self) {
        let (reply, done) = oneshot::channel();
        self.inputs.send(Input::Shutdown(reply)).unwrap();
        tokio::time::timeout(PATIENCE, done)
            .await
            .expect("the hub stops in time")
            .unwrap();
        (&mut self.hub).await.unwrap();
    }

    /// Ends the hub where it is, as a crash does.
    pub(super) async fn kill(&mut self) {
        self.hub.abort();
        assert!(
            (&mut self.hub)
                .await
                .is_err_and(|error| error.is_cancelled())
        );
    }

    pub(super) fn account(&self) -> AccountId {
        self.mailboxes.borrow()[0].0
    }

    pub(super) fn tokens(&self) -> Tokens {
        self.mailboxes.borrow()[0].1.clone()
    }

    pub(super) async fn second_account(&self) -> AccountId {
        let second = add_account(&self.store, 2).await;
        self.mailboxes
            .send_modify(|all| all.push((second, Tokens::default())));
        second
    }

    pub(super) fn send(&self, command: WritingCommand) {
        self.inputs.send(Input::Command(command)).unwrap();
    }

    pub(super) fn next_compose(&mut self) -> ComposeId {
        self.composes += 1;
        ComposeId(self.composes)
    }

    pub(super) async fn event(&mut self) -> WritingEvent {
        let event = tokio::time::timeout(PATIENCE, self.events.recv());
        let Ok(event) = event.await else {
            panic!("no event in time; heard {:#?}", self.heard);
        };
        match event.expect("the hub runs") {
            Event::Writing(event) => {
                self.heard.push(event.clone());
                event
            }
            other => panic!("{other:?}"),
        }
    }

    /// The first thing `wanted` finds in what is told from now on.
    pub(super) async fn find<T>(&mut self, wanted: impl Fn(&WritingEvent) -> Option<T>) -> T {
        loop {
            if let Some(found) = wanted(&self.event().await) {
                return found;
            }
        }
    }

    pub(super) async fn open(&mut self, start: Start) -> (ComposeId, Content) {
        let compose = self.next_compose();
        self.send(WritingCommand::Open { compose, start });
        (compose, self.content(compose).await)
    }

    pub(super) async fn content(&mut self, compose: ComposeId) -> Content {
        self.find(|event| match event {
            WritingEvent::Opened(content) if content.compose == compose => {
                Some((**content).clone())
            }
            WritingEvent::NotOpened {
                compose: not,
                problem,
            } if *not == compose => {
                panic!("not opened: {problem:?}")
            }
            _ => None,
        })
        .await
    }

    pub(super) async fn open_new(&mut self) -> ComposeId {
        self.open(Start::New { account: None }).await.0
    }

    /// What the user types, as the editor gives it.
    pub(super) fn write(&self, compose: ComposeId, text: &str) {
        self.send(WritingCommand::Edited { compose });
        self.send(WritingCommand::Content {
            compose,
            body: format!("<p>{text}</p>"),
            signature: None,
            quote: None,
        });
    }

    pub(super) fn address(&self, compose: ComposeId, to: &str) {
        self.send(WritingCommand::AddRecipients {
            compose,
            field: Field::To,
            text: to.to_owned(),
        });
    }

    pub(super) fn subject(&self, compose: ComposeId, subject: &str) {
        self.send(WritingCommand::SetSubject {
            compose,
            subject: subject.to_owned(),
        });
    }

    /// A mail with everything it needs.
    pub(super) async fn written(&mut self, text: &str) -> ComposeId {
        let compose = self.open_new().await;
        self.address(compose, "sam@example.com");
        self.subject(compose, "Lunch");
        self.write(compose, text);
        compose
    }

    pub(super) fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    pub(super) fn attach(&self, compose: ComposeId, name: &str, bytes: &[u8]) {
        self.send(WritingCommand::AttachFiles {
            compose,
            files: vec![self.file(name, bytes)],
            in_text: false,
        });
    }

    pub(super) async fn state(
        &mut self,
        compose: ComposeId,
        wanted: impl Fn(&DraftState) -> bool,
    ) -> DraftState {
        self.find(|event| match event {
            WritingEvent::State(state) if state.compose == compose && wanted(state) => {
                Some((**state).clone())
            }
            _ => None,
        })
        .await
    }

    /// Waits until the server has all of it.
    pub(super) async fn saved(&mut self, compose: ComposeId) -> DraftState {
        self.state(compose, |state| {
            matches!(state.save, SaveState::Saved { uploading: 0, .. })
        })
        .await
    }

    pub(super) async fn closed(&mut self, compose: ComposeId) -> Closed {
        self.find(|event| match event {
            WritingEvent::Closed {
                compose: closed,
                how,
            } if *closed == compose => Some(*how),
            WritingEvent::Blocked { blocker, .. } => panic!("{blocker:?}"),
            WritingEvent::Asked { question, .. } => panic!("{question:?}"),
            _ => None,
        })
        .await
    }

    /// Presses Send; the message's number.
    pub(super) async fn sends(&mut self, compose: ComposeId) -> DraftId {
        self.send(WritingCommand::Send {
            compose,
            anyway: false,
        });
        match self.closed(compose).await {
            Closed::Sending(draft) => draft,
            other => panic!("{other:?}"),
        }
    }

    pub(super) async fn notice(&mut self, wanted: impl Fn(&Notice) -> bool) -> Notice {
        self.find(|event| match event {
            WritingEvent::Notice(notice) if wanted(notice) => Some(notice.clone()),
            _ => None,
        })
        .await
    }

    /// Waits until the only message of the outbox is like this.
    pub(super) async fn outbox(&mut self, wanted: impl Fn(&OutboxState) -> bool) -> OutboxMessage {
        self.send(WritingCommand::QueryOutbox);
        self.find(|event| match event {
            WritingEvent::Outbox(messages) => {
                messages.iter().find(|one| wanted(&one.state)).cloned()
            }
            _ => None,
        })
        .await
    }

    /// Waits until nothing is in the outbox.
    pub(super) async fn outbox_is_empty(&mut self) {
        self.send(WritingCommand::QueryOutbox);
        self.find(|event| match event {
            WritingEvent::Outbox(messages) => messages.is_empty().then_some(()),
            _ => None,
        })
        .await;
    }

    /// Asks again and again until it is so.
    pub(super) async fn until(&self, what: &str, is_so: impl AsyncFn() -> bool) {
        let end = tokio::time::Instant::now() + PATIENCE;
        while !is_so().await {
            assert!(
                tokio::time::Instant::now() < end,
                "{what}: {:#?}",
                self.graph.asked()
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Puts a received message here and on the server.
    pub(super) async fn received(
        &self,
        id: &str,
        html: &str,
        files: &[(&str, &[u8])],
        change: impl FnOnce(&mut RemoteMessage),
    ) -> MessageId {
        self.graph.put(id, html, false, files);
        self.known(id, !files.is_empty(), change).await
    }

    /// The folders are known on this computer.
    pub(super) async fn folders(&self) {
        add_folders(&self.store, self.account()).await;
    }

    /// Renames a column of the database, so that what needs it fails.
    pub(super) fn rename(&self, table: &str, from: &str, to: &str) {
        rusqlite::Connection::open(self.dir.path().join("data").join("mail.db"))
            .unwrap()
            .execute_batch(&format!("ALTER TABLE {table} RENAME COLUMN {from} TO {to}"))
            .unwrap();
    }

    /// Puts a message here that the server has.
    pub(super) async fn known(
        &self,
        id: &str,
        has_attachments: bool,
        change: impl FnOnce(&mut RemoteMessage),
    ) -> MessageId {
        self.known_of(self.account(), id, has_attachments, change)
            .await
    }

    /// The same, of this account, which may have been removed.
    pub(super) async fn known_of(
        &self,
        account: AccountId,
        id: &str,
        has_attachments: bool,
        change: impl FnOnce(&mut RemoteMessage),
    ) -> MessageId {
        let inbox = add_folder(&self.store, account).await;
        self.known_in(inbox, id, has_attachments, change).await
    }

    /// The same, in this folder.
    pub(super) async fn known_in(
        &self,
        folder: FolderId,
        id: &str,
        has_attachments: bool,
        change: impl FnOnce(&mut RemoteMessage),
    ) -> MessageId {
        let mut message = RemoteMessage {
            server_id: id.parse().unwrap(),
            conversation: None,
            from: Some(person("Priya Raman", "priya@example.com")),
            sender: None,
            to: vec![
                person("Me", "me1@example.com"),
                person("Tom Becker", "tom@example.com"),
            ],
            cc: vec![person("Ana Ruiz", "ana@example.com")],
            subject: Subject::new("Plans"),
            preview: Preview::new("Preview"),
            received_at: Timestamp::now(),
            sent_at: None,
            read: true,
            draft: false,
            flag: FlagStatus::NotFlagged,
            flag_dates: None,
            categories: Vec::new(),
            importance: Importance::Normal,
            has_attachments,
            meeting: None,
            classification: Classification::Focused,
            size: None,
        };
        change(&mut message);
        let page = MessagePage {
            changes: vec![MessageChange::Upsert(message)],
            cursor: DeltaCursor::Done("delta".parse().unwrap()),
        };
        let applied = self.store.apply_message_page(folder, page).await.unwrap();
        // One that was opened from the list before is there already.
        applied
            .added
            .into_iter()
            .chain(applied.changed)
            .next()
            .unwrap()
    }
}

type Running = (mpsc::UnboundedSender<Input>, Events, JoinHandle<()>);

fn start(
    config: &WritingConfig,
    store: &Store,
    server: &MockServer,
    (mailboxes, network, settings): (
        &watch::Sender<Mailboxes<Tokens>>,
        &watch::Sender<Connectivity>,
        &watch::Sender<Settings>,
    ),
    mail: mpsc::UnboundedSender<crate::mail::Input>,
) -> Running {
    let base = url::Url::parse(&format!("{}/v1.0", server.uri())).unwrap();
    let graph = GraphConfig::default()
        .with_endpoint(GraphEndpoint::at(base).unwrap())
        .with_retry(RetryPolicy::new(
            1,
            Duration::from_millis(5),
            Duration::from_millis(50),
        ));
    let (tx, rx) = mpsc::unbounded_channel();
    let opened = super::super::open(Parts {
        config: config.clone(),
        store: store.clone(),
        clients: Clients::new(graph),
        mailboxes: mailboxes.subscribe(),
        network: network.subscribe(),
        settings: settings.subscribe(),
        notify: None,
        mail,
        events: EventSink::new(tx),
    });
    (opened.inputs, Events::new(rx), tokio::spawn(opened.run))
}
