//! A mailbox that behaves as Microsoft Graph's does, as far as writing needs it, and can fail or
//! stop answering at any request; and a bench that runs the hub against it.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use my_mail_auth::AccessToken;
use my_mail_gmail::GmailConfig;
use my_mail_graph::{
    AccessTokens, GraphConfig, GraphEndpoint, RetryPolicy, TokenProblem, TokenUnavailable,
};
use my_mail_model::{
    AccountId, AppRegistration, ClaimedAddress, Classification, DeltaCursor, DisplayName,
    FlagStatus, FolderId, FolderName, FolderRole, IdentityKey, Importance, Mailbox as Person,
    MessageId, NewAccount, Preview, RemoteFolder, RemoteMessage, Subject, Timestamp,
};
use my_mail_provider::Client;
use my_mail_provider::gmail::AnyTokens;
use my_mail_provider::imap::AnyCredentials;
use my_mail_provider::post::Post;
use my_mail_store::{FolderChange, FolderPage, MessageChange, MessagePage, Store};
use my_mail_sync::Connectivity;
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate, matchers};

use super::super::*;
use super::locks::Locks;
use crate::accounts::tokens::Reached;
use crate::mail::At;
use crate::protection::Opens;
use crate::reading::FromFiles;
use crate::reading::files::Copies;
use crate::test_server::own_server;
use crate::{Event, Events};

pub(super) const PATIENCE: Duration = Duration::from_mins(3);

pub(super) const PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0,
    8, 0, 0, 0, 8, 8, 6, 0, 0, 0, 0, 0, 0, 0,
];

// ----- The mailbox -----

/// What the server says a file is.
fn media_type(name: &str) -> &'static str {
    if name == "smime.p7s" {
        "application/pkcs7-signature"
    } else {
        "application/octet-stream"
    }
}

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
    pub(super) key: Option<String>,
    /// Its `Message-ID` without the brackets, at a server where a message is known by it.
    pub(super) internet_id: Option<String>,
    /// The message as it was given, when it was given whole. At a mail server every one is.
    pub(super) raw: Option<Vec<u8>>,
    /// Whose mailbox it is in, by [`Tokens::of`]: nobody else finds it there. 0 is everybody's.
    pub(super) owner: u8,
    pub(super) modified: u64,
    pub(super) files: Vec<Attached>,
    /// What another device did that no request has asked for since.
    pub(super) unseen: Unseen,
    pub(super) looked: Looked,
}

/// Graph has no "only if unchanged", so what another device does between my-mail's last look and the
/// write right after it is not seen. [`Looked`] tells that gap from any other.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Unseen {
    text: bool,
    files: bool,
    sending: bool,
}

/// How a message was looked at last. A write is excused for what it did not see only when nothing lay between:
/// it had its token already at that look, was not sent before in vain, and a file is only added or taken out
/// right after it was asked whether the message still is a draft.
#[derive(Debug, Clone, Default)]
pub(super) struct Looked {
    /// The number of the token that asked for its text, and for its files.
    text: usize,
    files: usize,
    /// It was asked whether it is a draft and for nothing else, and no file was added or taken out since.
    is_draft: bool,
    /// The kinds of writing that were turned away or got no answer since.
    in_vain: Vec<&'static str>,
}

/// What another device does to a draft, as far as it matters here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Act {
    Text,
    Person,
    File,
    /// It adds a file that looks like the last one there, or like the one that is just being uploaded.
    Alike,
    Sent,
    /// The first and the fifth.
    TextAndSent,
    Deleted,
}

/// Something [`Graph`] does to the message of a request itself: before the next one with this in it is
/// answered, or right after that.
struct Meanwhile {
    what: &'static str,
    is_after: bool,
    act: Act,
    /// The word of its own that it writes.
    word: String,
}

fn kind_of(method: &str, rest: &[&str]) -> Option<&'static str> {
    Some(match (method, rest) {
        ("PATCH", []) => "text",
        ("POST", ["send"]) => "send",
        ("POST", ["move" | "permanentDelete"]) => "move",
        ("POST" | "DELETE", ["attachments", ..]) => "files",
        _ => return None,
    })
}

/// What became of the messages, for a test that looks at all of it in the end.
#[derive(Debug, Clone, Default)]
pub(super) struct Record {
    /// The messages that were sent, by my-mail or not, as they were at that moment.
    pub(super) went: Vec<(bool, Mail)>,
    /// Texts and names of files that were changed in the gap that cannot be closed ([`Unseen`]).
    pub(super) excused: Vec<String>,
    /// The messages my-mail threw away: into Deleted Items, or for good.
    pub(super) moved: Vec<String>,
    /// The words of the [`Act`]s that were done. `Sent` and `Deleted` have none in the message.
    pub(super) acts: Vec<(Act, String)>,
    /// The sendings that were neither accepted nor turned away.
    pub(super) unanswered: usize,
    /// The drafts of sendings that had no answer and were never done, as they were then, once another device changed or deleted them:
    /// only the user can say that another one goes. Told by Gmail alone, where a draft keeps its number.
    pub(super) orphaned: Vec<Mail>,
    /// The drafts another device wrote anew before my-mail could hear that it had made them. Nothing says of them whose they were: they stay
    /// beside ours, and nobody can be told.
    pub(super) apart: Vec<String>,
    /// What was sent elsewhere just as it was, before my-mail could hear that it had made it. Found in Sent by its `Message-ID`, it is the
    /// mail that was to go.
    pub(super) sent_unheard: Vec<String>,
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
    /// It is done, but only after three more requests, and the answer does not say so.
    Late,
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
    acts: Vec<Meanwhile>,
    /// The requests that arrive once so many were asked for ([`Fault::Late`]).
    late: Vec<(usize, Request, String)>,
    is_late: bool,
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

/// Whether `line` has `what` in it; a `*` in that is anything, and `|` stands between one thing and another.
fn has(line: &str, what: &str) -> bool {
    what.split('|').any(|what| {
        let mut rest = line;
        what.split('*').all(|part| match rest.split_once(part) {
            Some((_, after)) => {
                rest = after;
                true
            }
            None => false,
        })
    })
}

/// Whose token a request came with ([`Tokens::of`]).
fn owner_of(request: &Request) -> u8 {
    let token = request.headers.get("authorization");
    let token = token.and_then(|token| token.to_str().ok());
    let owner = token.and_then(|token| token.rsplit('-').nth(1)?.parse().ok());
    owner.unwrap_or_default()
}

/// The number of the token a request came with.
fn token_of(request: &Request) -> usize {
    let token = request.headers.get("authorization");
    let token = token.and_then(|token| token.to_str().ok());
    let number = token.and_then(|token| token.rsplit('-').next()?.parse().ok());
    number.unwrap_or_default()
}

impl Attached {
    /// What it says, which tells it from every other: its name may be another's, too.
    pub(super) fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }
}

impl Mail {
    /// A draft that was made of a whole message. The provider reads in its header to whom it goes.
    fn whole(raw: Vec<u8>) -> Self {
        let text = String::from_utf8_lossy(&raw).into_owned();
        let header = text.split("\r\n\r\n").next().unwrap().replace("\r\n ", " ");
        let field = |name: &str| {
            let mut lines = header.lines();
            let value = lines.find_map(|line| line.strip_prefix(name));
            value.map(str::to_owned).unwrap_or_default()
        };
        let list = |name| {
            let all = field(name);
            let all = all.split(',').map(|one| {
                let one = one.rsplit('<').next().unwrap();
                one.trim_matches(['<', '>', ' ']).to_owned()
            });
            all.filter(|one| !one.is_empty()).collect()
        };
        Self {
            subject: field("Subject: "),
            to: list("To: "),
            cc: list("Cc: "),
            bcc: list("Bcc: "),
            internet_id: Some(field("Message-ID: ").trim_matches(['<', '>']).to_owned()),
            html: text,
            is_draft: true,
            raw: Some(raw),
            ..Self::default()
        }
    }

    /// Exchange shows nothing of a message that is encrypted, but a file with what is closed.
    fn shown_by_exchange(mut self) -> Self {
        if self.html.contains("multipart/encrypted") {
            self.html.clear();
            self.files = vec![Attached {
                id: "closed".to_owned(),
                name: "encrypted.asc".to_owned(),
                ..Attached::default()
            }];
        }
        self
    }

    /// All of it. One that was not laid here whole is one of another program, which has a file alone.
    fn source(&self) -> Option<Vec<u8>> {
        if self.raw.is_some() {
            return self.raw.clone();
        }
        let [file] = self.files.as_slice() else {
            return None;
        };
        let text = format!(
            "From: <priya@example.com>\r\nSubject: {}\r\nMessage-ID: <{}@example.org>\r\nMIME-Version: 1.0\r\n\
             Content-Type: application/pkcs7-mime; smime-type=enveloped-data; name={}\r\n\
             Content-Transfer-Encoding: base64\r\n\r\n{}\r\n",
            self.subject,
            self.id,
            file.name,
            BASE64_STANDARD.encode(&file.bytes)
        );
        Some(text.into_bytes())
    }

    fn is_seen_by(&self, owner: u8) -> bool {
        self.owner == 0 || owner == 0 || self.owner == owner
    }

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

    #[allow(clippy::too_many_lines, reason = "what the server does, call by call")]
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
            ("POST", []) if body.is_null() => {
                // The message whole, as it was sealed.
                let raw = BASE64_STANDARD.decode(&request.body).unwrap();
                let id = self.next("m");
                let mail = Mail {
                    id: id.clone(),
                    owner: owner_of(request),
                    modified: self.last,
                    ..Mail::whole(raw).shown_by_exchange()
                };
                let json = mail.json();
                self.mails.insert(id, mail);
                ResponseTemplate::new(201).set_body_json(json)
            }
            ("POST", []) => {
                let id = self.next("m");
                let mut mail = Mail {
                    id: id.clone(),
                    is_draft: true,
                    owner: owner_of(request),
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
                    .filter(|mail| mail.is_seen_by(owner_of(request)))
                    .filter(|mail| {
                        let names = [&mail.key, &mail.internet_id];
                        names.into_iter().flatten().any(|name| query.contains(name))
                    })
                    .filter(|mail| !mail.is_gone)
                    .map(Mail::json)
                    .collect();
                ok(json!({"value": found}))
            }
            (_, [id, rest @ ..]) => {
                let id = (*id).to_owned();
                let owner = owner_of(request);
                let mail = self.mails.get(&id);
                if mail.is_none_or(|mail| mail.is_gone || !mail.is_seen_by(owner)) {
                    return error(404, "ErrorItemNotFound");
                }
                self.about(method, &id, rest, &body, (request, address))
            }
            _ => error(405, "Synthetic"),
        }
    }

    /// Keeps [`Unseen`] and [`Looked`], and notes what this request does without anybody having seen it.
    fn note_gap(&mut self, method: &str, id: &str, rest: &[&str], request: &Request) {
        let token = token_of(request);
        let is_late = self.is_late;
        let mail = self.mails.get_mut(id).unwrap();
        let unseen = if is_late {
            // Nobody can stop it any more, whatever was seen since.
            Unseen {
                text: true,
                files: true,
                sending: true,
            }
        } else {
            mail.unseen
        };
        match (method, rest) {
            ("GET", []) => {
                let asked: String = request.url.query_pairs().map(|(_, value)| value).collect();
                let asks = |what| asked.split(',').any(|one| one == what);
                if asks("body") {
                    mail.unseen.text = false;
                    mail.looked.text = token;
                }
                if asks("lastModifiedDateTime") {
                    // Its date says whether it was changed, for one that is only thrown away.
                    mail.looked.text = token;
                }
                if asks("isDraft") {
                    mail.unseen.sending = false;
                    mail.looked.is_draft |= asked == "isDraft";
                }
                mail.looked.in_vain.clear();
            }
            ("GET", ["attachments"]) => {
                mail.unseen.files = false;
                mail.looked.files = token;
            }
            _ => {}
        }
        let Some(kind) = kind_of(method, rest) else {
            return;
        };
        // One that arrives late was right when it was asked for.
        let is_first = is_late || !mail.looked.in_vain.contains(&kind);
        let had_token = |look: usize| is_late || token <= look;
        // What is written, sent or thrown away now, or added to and taken from it.
        let (text, files, sending) = match kind {
            "text" => (unseen.text, false, unseen.sending),
            "files" => (false, false, unseen.sending),
            _ => (unseen.text, unseen.files, unseen.sending),
        };
        let has_looked = if kind == "files" {
            std::mem::take(&mut mail.looked.is_draft) || is_late
        } else {
            had_token(mail.looked.text)
        };
        if is_first && has_looked {
            if text {
                let words = format!("{} {}", mail.html, mail.to.join(" "));
                self.record.excused.push(words);
            }
            if files && had_token(mail.looked.files) {
                let names = mail
                    .files
                    .iter()
                    .flat_map(|file| [file.name.clone(), file.text()]);
                self.record.excused.extend(names);
            }
            if sending {
                self.record.excused.push(id.to_owned());
            }
        }
        if is_late && !mail.is_draft {
            self.record.excused.push(id.to_owned());
        }
    }

    /// Lets arrive what comes late.
    fn arrive(&mut self, number: usize, address: &str) {
        while let Some(at) = self.late.iter().position(|one| one.0 <= number) {
            let (_, request, path) = self.late.remove(at);
            self.is_late = true;
            self.answer(request.method.as_str(), &path, &request, address);
            self.is_late = false;
        }
    }

    /// Another device changes messages: they get a new date, and what was done is unseen.
    fn elsewhere(&mut self, change: impl FnOnce(&mut BTreeMap<String, Mail>)) {
        self.last += 1;
        let last = self.last;
        let before: Vec<Mail> = self.mails.values().cloned().collect();
        change(&mut self.mails);
        for was in before {
            let Some(mail) = self.mails.get_mut(&was.id) else {
                continue;
            };
            let files = |mail: &Mail| -> Vec<_> {
                let ids = mail.files.iter().map(|file| file.id.clone());
                ids.collect()
            };
            let has_words = mail.html != was.html || mail.to != was.to;
            if has_words || mail.touched {
                mail.touched = false;
                mail.modified = last;
            }
            let sending = was.is_draft && !mail.is_draft;
            mail.unseen.text |= has_words;
            mail.unseen.files |= files(mail) != files(&was);
            mail.unseen.sending |= sending;
            if sending {
                self.record.went.push((false, mail.clone()));
            }
        }
    }

    /// Does `act` to the message `id`, if it is a draft where drafts are. `uploading` is the name of a file on
    /// its way there.
    fn act(&mut self, id: &str, act: Act, word: &str, uploading: Option<&str>) -> bool {
        let is_there = |mail: &Mail| mail.is_draft && !mail.is_deleted && !mail.is_gone;
        let Some(mail) = self.mails.get(id).filter(|mail| is_there(mail)) else {
            return false;
        };
        let alike = uploading.map(str::to_owned).or_else(|| {
            let last = mail.files.last()?;
            Some(last.name.clone())
        });
        if act == Act::Alike && alike.is_none() {
            return false;
        }
        self.record.acts.push((act, word.to_owned()));
        self.asked
            .push(format!("another device: {act:?} {word} in {id}"));
        self.elsewhere(|mails| {
            let Some(mail) = mails.get_mut(id) else {
                return;
            };
            if matches!(act, Act::Text | Act::TextAndSent) {
                mail.html += &["<p>", word, "</p>"].concat();
            }
            if matches!(act, Act::Sent | Act::TextAndSent) {
                mail.is_draft = false;
            }
            let mut add = |name: String, text: String| {
                mail.files.push(Attached {
                    id: format!("other-{word}"),
                    name,
                    bytes: text.into_bytes(),
                    content_id: None,
                });
            };
            match act {
                Act::Person => mail.to.push(format!("{word}@example.com")),
                Act::File => add(format!("{word}.txt"), format!("{word}.txt")),
                Act::Alike => add(alike.unwrap_or_default(), format!("{word}.txt")),
                Act::Deleted => mail.is_deleted = true,
                Act::Text | Act::Sent | Act::TextAndSent => {}
            }
        });
        true
    }

    /// A request goes wrong: whoever sends it again has to look again first.
    fn note_vain(&mut self, line: &str, fault: Option<Fault>) {
        let mut parts = line.split(['/', ' ']).filter(|part| !part.is_empty());
        let method = parts.next().unwrap_or_default().to_owned();
        let rest: Vec<&str> = parts.skip(1).collect();
        let Some((id, rest)) = rest.split_first() else {
            return;
        };
        let kind = kind_of(&method, rest);
        if kind == Some("send") && !matches!(fault, Some(Fault::Refused(..))) {
            self.record.unanswered += 1;
        }
        if let Some((mail, kind)) = self.mails.get_mut(*id).zip(kind) {
            mail.looked.in_vain.push(kind);
        }
    }

    /// Does what was asked for around a request like this one.
    fn act_around(&mut self, line: &str, is_after: bool, body: &Value) {
        let is_now = |one: &Meanwhile| one.is_after == is_after && has(line, one.what);
        let Some(at) = self.acts.iter().position(is_now) else {
            return;
        };
        let id = line.split('/').nth(2).unwrap_or_default().to_owned();
        let name = body["name"].as_str();
        let one = self.acts.remove(at);
        if !self.act(&id, one.act, &one.word, name) && !self.mails.contains_key(&id) {
            // It was not about a message: the next one may be.
            self.acts.push(one);
        }
    }

    #[allow(clippy::too_many_lines, reason = "what the server does, call by call")]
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
            ("GET", ["$value"]) => match mail.source() {
                Some(raw) => ResponseTemplate::new(200).set_body_raw(raw, "text/plain"),
                None => error(405, "Synthetic"),
            },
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
            ("POST", ["permanentDelete"]) => {
                mail.is_gone = true;
                self.record.moved.push(id.to_owned());
                ResponseTemplate::new(204)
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
                    owner: owner_of(request),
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
                            "name": file.name, "contentType": media_type(&file.name),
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
        served.arrive(number, &address);
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        served.act_around(&line, false, &body);
        if let Some((_, change)) = served.meanwhile.take_if(|(what, _)| has(&line, what)) {
            served.mails.values_mut().for_each(change);
        }
        let at_number = served
            .fault_at
            .filter(|(at, _)| *at == number)
            .map(|(_, fault)| fault);
        let by_name = served.faults.iter().position(|(what, _)| has(&line, what));
        let fault = at_number.or_else(|| by_name.map(|at| served.faults.remove(at).1));
        let never = || ResponseTemplate::new(200).set_delay(Duration::from_secs(600));
        let answer = match fault {
            None => {
                let answer = served.answer(&method, &path, request, &address);
                match &served.slow {
                    Some((what, wait)) if has(&line, what) => answer.set_delay(*wait),
                    _ => answer,
                }
            }
            Some(Fault::Lost) => {
                served.answer(&method, &path, request, &address);
                error(503, "ServiceUnavailable")
            }
            Some(Fault::Late) => {
                // A question does nothing when it arrives, and its answer reaches nobody.
                if method != "GET" {
                    served
                        .late
                        .push((number + 3, request.clone(), path.clone()));
                }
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
        if fault.is_some() {
            served.note_vain(&line, fault);
        }
        if let Some((_, change)) = served.afterwards.take_if(|(what, _)| has(&line, what)) {
            served.mails.values_mut().for_each(change);
        }
        served.act_around(&line, true, &body);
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

    /// Waits until a request with `what` in it was asked for.
    pub(super) async fn was_asked(&self, what: &str) {
        let end = tokio::time::Instant::now() + PATIENCE;
        while self.count(what) == 0 {
            let now = tokio::time::Instant::now();
            assert!(now < end, "{what} was not asked for: {:#?}", self.asked());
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

    /// What comes to it from now on gets numbers after `last`, and not those of messages that are [`Self::put`] there.
    pub(super) fn count_on_from(&self, last: u64) {
        self.served.lock().unwrap().last = last;
    }

    /// Changes something as another device would.
    pub(super) fn elsewhere(&self, change: impl FnOnce(&mut BTreeMap<String, Mail>)) {
        self.served.lock().unwrap().elsewhere(change);
    }

    /// Another device does this to the draft `id` now.
    pub(super) fn act(&self, id: &str, act: Act, word: &str) {
        self.served.lock().unwrap().act(id, act, word, None);
    }

    /// Another device does this to a draft just before the next request with `what` in it that is about one is
    /// answered, or right after that.
    pub(super) fn act_around(&self, what: &'static str, is_after: bool, act: Act, word: String) {
        self.served.lock().unwrap().acts.push(Meanwhile {
            what,
            is_after,
            act,
            word,
        });
    }

    pub(super) fn record(&self) -> Record {
        self.served.lock().unwrap().record.clone()
    }

    /// Nothing goes wrong or takes long any more.
    pub(super) fn heal(&self) {
        let mut served = self.served.lock().unwrap();
        served.faults.clear();
        served.faults_after = None;
        served.acts.clear();
        served.slow = None;
        let address = self.address.lock().unwrap().clone();
        served.arrive(usize::MAX, &address);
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

    /// From now on the server gives this message as it came.
    pub(super) fn give_whole(&self, id: &str, raw: &[u8]) {
        let mut served = self.served.lock().unwrap();
        served.mails.get_mut(id).unwrap().raw = Some(raw.to_vec());
    }
}

// ----- The account -----

/// After how many requests more one is held, and by what.
type Held = (usize, Arc<Gate>);

/// A mailbox's token source, which can be told to fail and notes when its sign-in is refused.
#[derive(Clone, Default)]
pub(super) struct Tokens {
    pub(super) problem: Arc<Mutex<Option<TokenProblem>>>,
    pub(super) refused: Arc<Mutex<u32>>,
    /// It holds the request for a token after this many.
    gate: Arc<Mutex<Option<Held>>>,
    /// How long each takes.
    pub(super) wait: Arc<Mutex<Duration>>,
    owner: u8,
    /// Where the account is, if not at Microsoft.
    server: Option<Arc<MailServerAt>>,
    /// Or behind the Gmail API: its address, and what signs in there.
    gmail: Option<(GmailConfig, AnyTokens)>,
}

/// A mail server, and what `crates/sync` would tell its client of the folders there.
struct MailServerAt {
    reached: Reached,
    credentials: AnyCredentials,
    outlet: Post,
    paths: HashMap<my_mail_model::ServerId, String>,
}

/// How many tokens there were: each request says when it got its own.
static TOKENS: AtomicUsize = AtomicUsize::new(1);

/// Holds mails that are about to be written in the outbox, or files that are about to be copied into a mail, for as long
/// as a test wants: what it says meanwhile is said during that, however busy the computer is.
#[derive(Debug, Default)]
pub(crate) struct WriteGate {
    left: AtomicUsize,
    reached: Notify,
    opened: Notify,
}

impl WriteGate {
    pub(super) fn hold(&self, times: usize) {
        self.left.store(times, Ordering::SeqCst);
    }

    pub(super) fn open(&self) {
        self.opened.notify_one();
    }

    pub(crate) async fn pass(&self) {
        let less = |left: usize| left.checked_sub(1);
        let is_held = self
            .left
            .try_update(Ordering::SeqCst, Ordering::SeqCst, less);
        if is_held.is_ok() {
            self.reached.notify_one();
            self.opened.notified().await;
        }
    }
}

/// Holds a task in the middle of a step. Unlike at a [`WriteGate`] it does not hear there that it is to end, as one that
/// runs at that moment does not.
#[derive(Debug, Default)]
pub(crate) struct StepGate {
    is_shut: Mutex<bool>,
    opened: std::sync::Condvar,
    is_due: std::sync::atomic::AtomicBool,
    reached: Notify,
}

impl StepGate {
    /// The next one that comes is held.
    pub(super) fn hold(&self) {
        *self.is_shut.lock().unwrap() = true;
        self.is_due.store(true, Ordering::SeqCst);
    }

    pub(super) async fn is_reached(&self) {
        let held = tokio::time::timeout(PATIENCE, self.reached.notified());
        held.await.expect("a task comes to this step");
    }

    pub(super) fn open(&self) {
        *self.is_shut.lock().unwrap() = false;
        self.opened.notify_all();
    }

    pub(crate) fn pass(&self) {
        if !self.is_due.swap(false, Ordering::SeqCst) {
            return;
        }
        self.reached.notify_one();
        // The other tasks of this thread go on elsewhere.
        tokio::task::block_in_place(|| {
            let shut = self.is_shut.lock().unwrap();
            let waited = self
                .opened
                .wait_timeout_while(shut, PATIENCE, |is_shut| *is_shut);
            assert!(!waited.unwrap().1.timed_out(), "nobody let it go on");
        });
    }
}

/// Lets the next task that comes to this place die, as a fault of ours would.
#[derive(Debug, Default)]
pub(crate) struct Death(Mutex<Option<bool>>);

impl Death {
    pub(super) fn comes(&self, is_after: bool) {
        *self.0.lock().unwrap() = Some(is_after);
    }

    pub(crate) fn at(&self, is_after: bool) {
        let is_here = self.0.lock().unwrap().take_if(|at| *at == is_after);
        assert!(is_here.is_none(), "it dies here, as the test wants it to");
    }
}

/// Holds the next request that asks for a token, or whatever comes to it, until it is opened.
#[derive(Debug, Default)]
pub(super) struct Gate {
    reached: Notify,
    opened: Notify,
}

impl Gate {
    pub(super) async fn reached(&self) {
        let reached = tokio::time::timeout(PATIENCE, self.reached.notified());
        reached.await.expect("something is asked for");
    }

    /// Stands here until it is opened.
    pub(super) async fn pass(&self) {
        self.reached.notify_one();
        self.opened.notified().await;
    }

    pub(super) fn open(&self) {
        self.opened.notify_one();
    }
}

impl Tokens {
    /// Those of an account whose mail no other sees.
    pub(super) fn of(owner: u8) -> Self {
        Self {
            owner,
            ..Self::default()
        }
    }

    /// Those of an account at a mail server, whose folders are at `paths`.
    pub(super) fn at_server(
        mut self,
        reached: Reached,
        paths: HashMap<my_mail_model::ServerId, String>,
        credentials: impl FnOnce(Self) -> AnyCredentials,
    ) -> Self {
        let credentials = credentials(self.clone());
        let (tls, outgoing) = (reached.tls.clone(), reached.outgoing.clone());
        self.server = Some(Arc::new(MailServerAt {
            outlet: Post::new(tls, outgoing, credentials.clone()),
            reached,
            credentials,
            paths,
        }));
        self
    }

    /// Those of an account behind the Gmail API.
    pub(super) fn at_gmail(
        mut self,
        config: GmailConfig,
        tokens: impl FnOnce(Self) -> AnyTokens,
    ) -> Self {
        self.gmail = Some((config, tokens(self.clone())));
        self
    }

    pub(super) fn problem(&self, problem: Option<TokenProblem>) {
        *self.problem.lock().unwrap() = problem;
    }

    pub(super) fn hold_next(&self) -> Arc<Gate> {
        self.hold_after(0)
    }

    /// The same for the one after the next `number`.
    pub(super) fn hold_after(&self, number: usize) -> Arc<Gate> {
        let gate = Arc::<Gate>::default();
        *self.gate.lock().unwrap() = Some((number, Arc::clone(&gate)));
        gate
    }
}

impl AccessTokens for Tokens {
    fn access_token(&self) -> impl Future<Output = Result<AccessToken, TokenUnavailable>> + Send {
        let problem = *self.problem.lock().unwrap();
        let (wait, owner) = (*self.wait.lock().unwrap(), self.owner);
        let gate = {
            let mut gate = self.gate.lock().unwrap();
            match &mut *gate {
                Some((left @ 1.., _)) => {
                    *left -= 1;
                    None
                }
                _ => gate.take().map(|(_, gate)| gate),
            }
        };
        async move {
            if let Some(gate) = gate {
                gate.pass().await;
            }
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
            match problem {
                Some(problem) => Err(TokenUnavailable::bare(problem)),
                None => Ok(AccessToken::new(
                    format!(
                        "fake-token-{owner}-{}",
                        TOKENS.fetch_add(1, Ordering::SeqCst)
                    ),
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

    fn at(&self) -> At {
        if let Some((config, tokens)) = &self.gmail {
            return At::Gmail(Box::new(config.clone()), tokens.clone());
        }
        self.server.as_ref().map_or(At::Microsoft, |server| {
            At::Server(Box::new(server.reached.clone()), server.credentials.clone())
        })
    }

    fn outgoing(&self) -> Option<Post> {
        self.server.as_ref().map(|server| server.outlet.clone())
    }
}

pub(super) async fn add_account(store: &Store, n: u8) -> AccountId {
    let guid = |tail: u8| format!("00000000-0000-4000-8000-0000000000{tail:02x}");
    let new = NewAccount::microsoft(
        IdentityKey {
            tenant_id: guid(0xaa).parse().unwrap(),
            object_id: guid(n).parse().unwrap(),
        },
        format!("me{n}@example.com").parse().unwrap(),
        DisplayName::new("Test Person"),
        AppRegistration::MyMail,
    );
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

/// What the disk can refuse on the way of a mail (`sending-smtp.md` §4.2), one thing at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refusal {
    /// That an attempt begins.
    Begin,
    /// That there are parcels.
    Seal,
    /// Where one lies at its provider.
    Lay,
    /// That the end of one may leave.
    Mark,
    /// What came of it.
    Settle,
    /// That it is to go a second time.
    Again,
    /// That they are thrown away.
    Unseal,
    /// What became of the copy in Sent.
    SetCopy,
}

impl Refusal {
    pub(super) const OF_PARCELS: [Self; 6] = [
        Self::Seal,
        Self::Mark,
        Self::Settle,
        Self::Again,
        Self::Unseal,
        Self::SetCopy,
    ];

    /// The statement that does it, as a trigger names it.
    const fn statement(self) -> &'static str {
        match self {
            Self::Begin => {
                "UPDATE OF state ON outbox \
                 WHEN NEW.state LIKE 'sending%' AND OLD.state NOT LIKE 'sending%'"
            }
            Self::Seal => "INSERT ON parcels",
            Self::Lay => "UPDATE OF remote ON parcels WHEN NEW.marked_at IS NULL",
            Self::Mark => {
                "UPDATE OF marked_at ON parcels \
                 WHEN OLD.marked_at IS NULL AND NEW.marked_at IS NOT NULL AND NEW.state = OLD.state"
            }
            Self::Settle => {
                "UPDATE OF state, marked_at ON parcels WHEN NEW.may_be_out = OLD.may_be_out \
                 AND (NEW.state <> OLD.state OR OLD.marked_at IS NOT NULL AND NEW.marked_at IS NULL)"
            }
            Self::Again => "UPDATE OF may_be_out ON parcels WHEN NEW.may_be_out > OLD.may_be_out",
            Self::Unseal => "DELETE ON parcels",
            Self::SetCopy => {
                "UPDATE OF copy ON parcels WHEN NEW.copy <> OLD.copy AND NEW.state = OLD.state"
            }
        }
    }
}

pub(super) struct Bench {
    pub(super) graph: Graph,
    server: MockServer,
    pub(super) store: Store,
    pub(super) mailboxes: watch::Sender<Mailboxes<Tokens>>,
    pub(super) network: watch::Sender<Connectivity>,
    pub(super) settings: watch::Sender<Settings>,
    /// What the mail hub is told.
    pub(super) mail: mpsc::UnboundedReceiver<crate::mail::Input>,
    /// What the reading hub is told: how the answers to invitations go.
    pub(super) reading: mpsc::UnboundedReceiver<crate::reading::Input>,
    /// The messages that are files and open.
    pub(super) from_files: FromFiles,
    /// What my-mail puts where other programs can take it.
    pub(super) copies: Copies,
    /// What the accounts are told.
    pub(super) accounts: mpsc::UnboundedReceiver<crate::accounts::manager::Input>,
    tell: Told,
    pub(super) inputs: mpsc::UnboundedSender<Input>,
    pub(super) events: Events,
    hub: JoinHandle<()>,
    pub(super) config: WritingConfig,
    /// Our keys and everybody else's.
    pub(super) locks: Arc<Locks>,
    composes: u64,
    /// Everything that was told and not asked for by a test.
    pub(super) heard: Vec<WritingEvent>,
    /// The sync did not tell the clients yet where the folders of a mail server are.
    pub(super) is_unsynced: bool,
    pub(super) dir: tempfile::TempDir,
}

fn quick() -> WritingConfig {
    WritingConfig {
        save_after: Duration::from_millis(20),
        save_at_least: Duration::from_millis(200),
        save_there_every: Duration::from_millis(40),
        text_patience: Duration::from_millis(500),
        retry_after: Duration::from_millis(100),
        pauses: [Duration::from_millis(50); 4],
        reached_pauses: [Duration::from_millis(50); 6],
        undo_discard: Duration::from_millis(300),
        key_patience: Duration::from_secs(20),
        send_patience: Duration::from_millis(100),
        late_patience: Duration::from_millis(400),
        look_holds: my_mail_graph::CHECK_HOLDS,
        look_pauses: [20, 60, 150].map(Duration::from_millis),
        look_quietly: Duration::from_millis(400),
        look_patience: Duration::from_secs(5),
        end_patience: Duration::from_secs(5),
        copy_pauses: [10, 30].map(Duration::from_millis),
        copy_pauses_kept: [60, 120].map(Duration::from_millis),
        copy_late: [30, 80].map(Duration::from_millis),
        undo_second: Duration::from_secs(1),
        // As it is: a busy machine draws out what the tests hear, and nobody is quicker.
        time_to_see: Duration::from_secs(1),
        quit_patience: Duration::from_secs(2),
        outbox_gate: Arc::default(),
        copy_gate: Arc::default(),
        seal_gate: Arc::default(),
        open_gate: Arc::default(),
        save_gate: Arc::default(),
        handing_dies: Arc::default(),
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
        let dir = tempfile::tempdir().unwrap();
        Self::at(dir, Connectivity::Online).await
    }

    /// A bench over the `database` of an earlier version and the `files` of its drafts, by their names, without a connection at first.
    pub(super) async fn over(database: &[u8], files: &[(String, &[u8])]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("data/drafts")).unwrap();
        std::fs::write(dir.path().join("data/mail.db"), database).unwrap();
        for (name, bytes) in files {
            std::fs::write(dir.path().join("data/drafts").join(name), bytes).unwrap();
        }
        Self::at(dir, Connectivity::Offline).await
    }

    async fn at(dir: tempfile::TempDir, network: Connectivity) -> Self {
        let graph = Graph::default();
        let server = own_server().await;
        *graph.address.lock().unwrap() = server.uri();
        Mock::given(matchers::any())
            .respond_with(graph.clone())
            .mount(&server)
            .await;
        let store = Store::open(dir.path().join("data")).await.unwrap();
        let first = match store.accounts().await.unwrap().first() {
            Some(known) => known.id,
            None => add_account(&store, 1).await,
        };
        let mailboxes = watch::Sender::new(vec![(first, Tokens::default())]);
        let network = watch::Sender::new(network);
        let settings = watch::Sender::new(Settings {
            undo_send: UndoWindow::Off,
            ..Settings::default()
        });
        let config = quick();
        let follow = (&mailboxes, &network, &settings);
        let (tell_mail, mail) = mpsc::unbounded_channel();
        let (tell_reading, reading) = mpsc::unbounded_channel();
        let from_files = FromFiles::default();
        let copies = Copies::new(Some(dir.path().join("cache")));
        let (tell_accounts, accounts) = mpsc::unbounded_channel();
        let tell = Told {
            mail: tell_mail,
            reading: tell_reading,
            accounts: tell_accounts,
            from_files: from_files.clone(),
            copies: copies.clone(),
        };
        let locks = Arc::<Locks>::default();
        let (inputs, events, hub) = start(&config, &store, &server, follow, &tell, true, &locks);
        inputs.send(Input::Command(WritingCommand::Listen)).unwrap();
        Self {
            graph,
            server,
            store,
            mailboxes,
            network,
            settings,
            mail,
            reading,
            from_files,
            copies,
            accounts,
            tell,
            inputs,
            events,
            hub,
            config,
            locks,
            composes: 0,
            heard: Vec::new(),
            is_unsynced: false,
            dir,
        }
    }

    /// Starts another hub over the same store, and the interface is there.
    pub(super) fn start(&mut self) {
        self.start_unheard();
        self.send(WritingCommand::Listen);
    }

    /// The same before the interface is there.
    pub(super) fn start_unheard(&mut self) {
        let follow = (&self.mailboxes, &self.network, &self.settings);
        let (inputs, events, hub) = start(
            &self.config,
            &self.store,
            &self.server,
            follow,
            &self.tell,
            !self.is_unsynced,
            &self.locks,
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

    /// A client of the first account beside the hub's.
    pub(super) fn graph_client(&self) -> my_mail_graph::GraphClient<Tokens> {
        my_mail_graph::GraphClient::new(graph_at(&self.server), self.tokens()).unwrap()
    }

    /// A client of this account as the hub makes one.
    pub(super) fn client_of(&self, account: AccountId, tokens: &Tokens) -> Client<Tokens> {
        let clients = Clients::new(graph_at(&self.server), self.store.clone());
        learn_folders(&clients, account, tokens);
        clients.mailbox(account, tokens).unwrap()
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

    /// A mail with a text that only the editor has yet. The first version goes to the server as soon as my-mail has the text, so nothing
    /// is there before [`Self::sends_typed`] when `save_after` is long.
    pub(super) async fn typed(&mut self) -> ComposeId {
        let compose = self.open_new().await;
        self.address(compose, "sam@example.com");
        self.subject(compose, "Lunch");
        self.send(WritingCommand::Edited { compose });
        compose
    }

    /// Presses Send, and gives the text when it is asked for.
    pub(super) async fn sends_typed(&mut self, compose: ComposeId, text: &str) -> DraftId {
        self.send(WritingCommand::Send {
            compose,
            anyway: false,
        });
        self.find(|event| matches!(event, WritingEvent::ContentWanted { .. }).then_some(()))
            .await;
        self.write(compose, text);
        match self.closed(compose).await {
            Closed::Sending(draft) => draft,
            other => panic!("{other:?}"),
        }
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
        self.execute(&format!("ALTER TABLE {table} RENAME COLUMN {from} TO {to}"));
    }

    /// Where my-mail keeps its data.
    pub(super) fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    /// Does this to the database, beside my-mail.
    pub(super) fn execute(&self, sql: &str) {
        self.database().execute_batch(sql).unwrap();
    }

    /// The same, where it may be refused.
    pub(super) fn try_execute(&self, sql: &str) -> rusqlite::Result<()> {
        self.database().execute_batch(sql)
    }

    /// The disk does not take this until [`Self::allow`].
    pub(super) fn refuse(&self, what: Refusal) {
        let on = what.statement();
        self.execute(&format!(
            "CREATE TRIGGER refuse_{what:?} BEFORE {on} BEGIN SELECT RAISE(FAIL, 'full'); END;"
        ));
    }

    pub(super) fn allow(&self, what: Refusal) {
        self.execute(&format!("DROP TRIGGER refuse_{what:?};"));
    }

    /// The files of all parcels are cut short, as by a disk that lost their ends.
    pub(super) fn cut_parcels(&self) {
        let database = self.database();
        let mut rows = database.prepare("SELECT file FROM parcels").unwrap();
        let names = rows.query_map([], |row| row.get::<_, String>(0)).unwrap();
        for name in names {
            let path = self.data().join("drafts").join(name.unwrap());
            let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
            file.set_len(file.metadata().unwrap().len() / 2).unwrap();
        }
    }

    /// One byte of every sealed file is another one, and its length is the same.
    pub(super) fn spoil_parcels(&self) {
        let database = self.database();
        let mut rows = database.prepare("SELECT file FROM parcels").unwrap();
        let names = rows.query_map([], |row| row.get::<_, String>(0)).unwrap();
        for name in names {
            let path = self.data().join("drafts").join(name.unwrap());
            let mut bytes = std::fs::read(&path).unwrap();
            let last = bytes.len() - 5;
            bytes[last] ^= 1;
            std::fs::write(path, bytes).unwrap();
        }
    }

    fn database(&self) -> rusqlite::Connection {
        let database = rusqlite::Connection::open(self.data().join("mail.db")).unwrap();
        // Longer than any write that is slow on purpose.
        database.busy_timeout(PATIENCE).unwrap();
        database
    }

    /// The next `times` that a mail is put in the outbox, the disk takes about `wait` for it.
    pub(super) fn slow_outbox(&self, times: u32, wait: Duration) {
        let count = |to: u64| {
            format!(
                "SELECT count(*) FROM (WITH RECURSIVE n(i) AS \
                 (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {to}) SELECT i FROM n)"
            )
        };
        let first = 200_000;
        let begun = std::time::Instant::now();
        self.execute(&count(first));
        let each = begun.elapsed().as_nanos().max(1);
        let to = u64::try_from(u128::from(first) * wait.as_nanos() / each).unwrap();
        self.execute(&format!(
            "CREATE TABLE IF NOT EXISTS slow (is_left INTEGER); \
             DROP TRIGGER IF EXISTS slow_outbox; \
             CREATE TRIGGER slow_outbox BEFORE INSERT ON outbox \
             WHEN EXISTS (SELECT 1 FROM slow) \
             AND NOT EXISTS (SELECT 1 FROM outbox WHERE draft_id = NEW.draft_id) \
             BEGIN DELETE FROM slow WHERE rowid = (SELECT min(rowid) FROM slow); {}; END;",
            count(to)
        ));
        for _ in 0..times {
            self.execute("INSERT INTO slow VALUES (1)");
        }
    }

    /// The next `times` that a mail is about to be written in the outbox, that waits for [`Self::outbox_goes_on`].
    pub(super) fn hold_outbox(&self, times: usize) {
        self.config.outbox_gate.hold(times);
    }

    /// Waits until a mail is held there.
    pub(super) async fn outbox_is_held(&self) {
        let held = tokio::time::timeout(PATIENCE, self.config.outbox_gate.reached.notified());
        held.await.expect("it is put in the outbox");
    }

    /// Lets the mail that is held be written. What was sent to the hub before is heard before its window goes.
    pub(super) fn outbox_goes_on(&self) {
        self.config.outbox_gate.open();
    }

    /// The next `times` that a mail is about to be sealed, it waits for good, or until it is ended.
    pub(super) fn hold_sealing(&self, times: usize) {
        self.config.seal_gate.hold(times);
    }

    /// Waits until the sealing of a mail is held.
    pub(super) async fn sealing_is_held(&self) {
        let held = tokio::time::timeout(PATIENCE, self.config.seal_gate.reached.notified());
        held.await.expect("it is sealed");
    }

    /// The next draft of this computer that is opened waits until [`Self::opening_goes_on`].
    pub(super) fn hold_opening(&self) {
        self.config.open_gate.hold(1);
    }

    /// Waits until one is held there.
    pub(super) async fn opening_is_held(&self) {
        let held = tokio::time::timeout(PATIENCE, self.config.open_gate.reached.notified());
        held.await.expect("it is opened");
    }

    /// How many more sealings would be held.
    pub(super) fn sealings_left(&self) -> usize {
        self.config.seal_gate.left.load(Ordering::SeqCst)
    }

    /// How many more would be held.
    pub(super) fn holds_left(&self) -> usize {
        self.config.outbox_gate.left.load(Ordering::SeqCst)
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
            protection: None,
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

fn graph_at(server: &MockServer) -> GraphConfig {
    let base = url::Url::parse(&format!("{}/v1.0", server.uri())).unwrap();
    GraphConfig::default()
        .with_endpoint(GraphEndpoint::at(base).unwrap())
        .with_retry(RetryPolicy::new(
            1,
            Duration::from_millis(5),
            Duration::from_millis(50),
        ))
}

/// The hub's client of an account at a mail server knows its folders by the sync, which does not run here.
fn learn_folders(clients: &Clients<Tokens>, account: AccountId, tokens: &Tokens) {
    if let Some(server) = &tokens.server
        && let Ok(client) = clients.mailbox(account, tokens)
        && let Some(paths) = client.paths()
    {
        paths.renew(server.paths.clone());
    }
}

/// Where the hub tells the others.
struct Told {
    mail: mpsc::UnboundedSender<crate::mail::Input>,
    reading: mpsc::UnboundedSender<crate::reading::Input>,
    accounts: mpsc::UnboundedSender<crate::accounts::manager::Input>,
    from_files: FromFiles,
    copies: Copies,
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
    tell: &Told,
    is_synced: bool,
    locks: &Arc<Locks>,
) -> Running {
    let (tx, rx) = mpsc::unbounded_channel();
    let clients = Clients::new(graph_at(server), store.clone());
    for (account, tokens) in mailboxes.borrow().iter().filter(|_| is_synced) {
        learn_folders(&clients, *account, tokens);
    }
    let opened = super::super::open(Parts {
        config: config.clone(),
        store: store.clone(),
        clients,
        mailboxes: mailboxes.subscribe(),
        network: network.subscribe(),
        settings: settings.subscribe(),
        notify: None,
        mail: tell.mail.clone(),
        reading: Some(tell.reading.clone()),
        accounts: Some(tell.accounts.downgrade()),
        from_files: tell.from_files.clone(),
        copies: tell.copies.clone(),
        events: EventSink::new(tx),
        protects: Some(locks.clone()),
        opens: (!locks.state().is_missing).then(|| locks.clone() as Arc<dyn Opens>),
        key_news: Some(locks.news.subscribe()),
        keys_say: Some(locks.say()),
    });
    (opened.inputs, Events::new(rx), tokio::spawn(opened.run))
}
