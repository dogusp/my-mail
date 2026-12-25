//! What the fake mailbox does when it is asked to change something: messages (alone and in
//! `$batch`), folders, categories and the senders of Focused and Other. Statuses and codes as in
//! Microsoft's reference.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};
use wiremock::{Request, ResponseTemplate};

use super::{Addresses, Folder, State, WELL_KNOWN};

/// How one request of a batch goes wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trouble {
    /// It is answered with this, and not done.
    Refused(u16, &'static str),
    /// It is done, and answered as if it had failed.
    DoneButFailed,
    /// The same with a mail that is sent, which cannot be found anywhere afterwards.
    DoneAndNowhere,
}

/// The next `times` writes whose method and path contain `part` go wrong.
#[derive(Debug, Clone)]
pub(crate) struct WriteFault {
    pub(crate) part: String,
    pub(crate) times: u32,
    pub(crate) trouble: Trouble,
}

type Answer = (u16, Value);

pub(super) fn refused(status: u16, code: &str) -> Answer {
    (
        status,
        json!({"error": {"code": code, "message": "A made-up message."}}),
    )
}

fn gone() -> Answer {
    refused(404, "ErrorItemNotFound")
}

/// Where a message that was given whole is kept, as it came.
const WHOLE: &str = "whole";

/// A message given as MIME, in Base64: what its header says of it, and the message itself.
fn whole_message(body: &[u8]) -> Value {
    let whole = String::from_utf8(BASE64.decode(body).unwrap()).unwrap();
    let (header, _) = whole.split_once("\r\n\r\n").unwrap();
    let header = header.replace("\r\n ", " ").replace("\r\n\t", " ");
    let line = |name: &str| {
        header.split("\r\n").find_map(|line| {
            let (own, value) = line.split_once(": ")?;
            own.eq_ignore_ascii_case(name)
                .then(|| value.trim().to_owned())
        })
    };
    let people = |name: &str| -> Value {
        let line = line(name).unwrap_or_default();
        let all = line.split(',').filter(|one| !one.trim().is_empty());
        all.map(|one| {
            let address = one.rsplit('<').next().unwrap_or(one);
            let address = address.trim().trim_end_matches('>');
            json!({"emailAddress": {"name": address, "address": address}})
        })
        .collect()
    };
    json!({
        "subject": line("subject").unwrap_or_default(),
        "internetMessageId": line("message-id"),
        "toRecipients": people("to"),
        "ccRecipients": people("cc"),
        "bccRecipients": people("bcc"),
        "body": {"contentType": "text", "content": ""},
        WHOLE: whole,
    })
}

/// The parts of an address after `/me/`.
fn segments(path: &str) -> Vec<String> {
    let me = path.strip_prefix("/me/").unwrap();
    me.split('/')
        .map(|part| {
            url::form_urlencoded::parse(format!("x={part}").as_bytes())
                .next()
                .unwrap()
                .1
                .into_owned()
        })
        .collect()
}

fn text(body: &Value, name: &str) -> Option<String> {
    body.get(name)?.as_str().map(str::to_owned)
}

impl State {
    pub(crate) fn write_fails(&mut self, part: &str, times: u32, trouble: Trouble) {
        self.write_faults.push(WriteFault {
            part: part.to_owned(),
            times,
            trouble,
        });
    }

    /// How many writes had `part` in their method and path.
    pub(crate) fn wrote(&self, part: &str) -> usize {
        self.writes.iter().filter(|one| one.contains(part)).count()
    }

    pub(super) fn answer_write(&mut self, request: &Request) -> ResponseTemplate {
        let method = request.method.to_string();
        let path = request.url.path().to_owned();
        let is_whole = request
            .headers
            .get("content-type")
            .is_some_and(|kind| kind == "text/plain");
        let body: Value = if is_whole {
            whole_message(&request.body)
        } else {
            serde_json::from_slice(&request.body).unwrap_or_default()
        };
        let path = path.strip_prefix("/v1.0").unwrap().to_owned();
        if path != "/$batch" {
            let (status, answer) = self.write(&method, &path, &body);
            let template = ResponseTemplate::new(status);
            return if answer.is_null() {
                template
            } else {
                template.set_body_json(answer)
            };
        }
        let mut statuses = std::collections::HashMap::new();
        let responses: Vec<Value> = body["requests"]
            .as_array()
            .unwrap()
            .iter()
            .map(|one| {
                let (method, url) = (
                    one["method"].as_str().unwrap(),
                    one["url"].as_str().unwrap(),
                );
                assert!(
                    one["headers"]["Prefer"]
                        .as_str()
                        .unwrap()
                        .contains("ImmutableId"),
                    "ids that do not change when a message moves"
                );
                let depends = one["dependsOn"].as_array().into_iter().flatten();
                let is_done = |id: &Value| matches!(statuses.get(id), Some(200..=299));
                let (status, body) = if !depends.into_iter().all(is_done) {
                    refused(424, "FailedDependency")
                } else if method == "GET" {
                    self.find(url)
                } else {
                    self.write(method, url, &one["body"])
                };
                statuses.insert(one["id"].clone(), status);
                json!({"id": one["id"], "status": status, "body": body})
            })
            .collect();
        ResponseTemplate::new(200).set_body_json(json!({ "responses": responses }))
    }

    /// A `GET` inside a batch: whether something is where its address says.
    fn find(&mut self, url: &str) -> Answer {
        let said = format!("GET {url}");
        let fault = self.write_faults.iter_mut().find(|fault| {
            fault.times > 0 && fault.part.starts_with("GET ") && said.contains(&fault.part)
        });
        if let Some(WriteFault {
            times,
            trouble: Trouble::Refused(status, code),
            ..
        }) = fault
        {
            *times -= 1;
            return refused(*status, code);
        }
        let path = url.split('?').next().unwrap();
        let parts = segments(path);
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        let ["mailFolders", folder, kind, id] = parts.as_slice() else {
            eprintln!("the made-up server doesn't know GET {path} in a batch");
            return refused(400, "BadRequest");
        };
        if self.is_at(folder, kind, id) {
            (200, json!({"id": id}))
        } else {
            gone()
        }
    }

    /// Whether the address of `id` through `folder` finds it.
    fn is_at(&self, folder: &str, kind: &str, id: &str) -> bool {
        let is_in = match kind {
            "messages" => self.messages.get(id).map(|message| &message.folder),
            _ => self.folders.get(id).map(|folder| &folder.parent),
        };
        match self.by_folder {
            Addresses::ByPlace => is_in.is_some_and(|is_in| is_in == folder),
            Addresses::ById => is_in.is_some(),
            Addresses::Broken => false,
        }
    }

    fn write(&mut self, method: &str, path: &str, body: &Value) -> Answer {
        let said = format!("{method} {path}");
        self.writes.push(said.clone());
        let trouble = self
            .write_faults
            .iter_mut()
            .find(|fault| fault.times > 0 && said.contains(&fault.part))
            .map(|fault| {
                fault.times -= 1;
                fault.trouble
            });
        let answer = match trouble {
            Some(Trouble::Refused(status, code)) => refused(status, code),
            Some(Trouble::DoneButFailed) => {
                self.do_write(method, path, body);
                refused(500, "ErrorInternalServerError")
            }
            Some(Trouble::DoneAndNowhere) => {
                self.do_write(method, path, body);
                self.destroy(&segments(path)[1]);
                refused(500, "ErrorInternalServerError")
            }
            None => self.do_write(method, path, body),
        };
        self.forget_look(path);
        answer
    }

    /// A whole request was turned away, with everything in it.
    pub(super) fn turned_away(&mut self, request: &Request) {
        self.forget_look(request.url.path());
        let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
        for part in body["requests"].as_array().into_iter().flatten() {
            self.forget_look(part["url"].as_str().unwrap());
        }
    }

    fn do_write(&mut self, method: &str, path: &str, body: &Value) -> Answer {
        let decoded = segments(path);
        let parts: Vec<&str> = decoded.iter().map(String::as_str).collect();
        match (method, parts.as_slice()) {
            ("POST", ["messages"]) => {
                let id = self.add_draft(body);
                (201, self.message_json(&id, None))
            }
            ("POST", ["messages", id, "send"]) => self.send(id),
            (
                "POST",
                [
                    "messages",
                    id,
                    verb @ ("createReply" | "createReplyAll" | "createForward"),
                ],
            ) => self.answer_message(id, verb),
            ("PATCH", ["messages", id]) => self.patch_message(id, body),
            ("POST", ["messages", id, "move"]) => {
                let Some(to) = self.destination(body) else {
                    return gone();
                };
                if !self.messages.contains_key(*id) {
                    return gone();
                }
                self.move_message(id, &to);
                (201, json!({"id": id}))
            }
            ("POST", ["messages", id, "permanentDelete"]) => {
                if !self.messages.contains_key(*id) {
                    return gone();
                }
                self.destroy(id);
                (204, Value::Null)
            }
            (
                "POST",
                [
                    "mailFolders",
                    folder,
                    kind @ "messages",
                    id,
                    "permanentDelete",
                ],
            ) => {
                if !self.is_at(folder, kind, id) {
                    return gone();
                }
                self.destroy(id);
                (204, Value::Null)
            }
            ("DELETE", ["mailFolders", folder, kind @ "childFolders", id]) => {
                if !self.is_at(folder, kind, id) {
                    return gone();
                }
                self.destroy_folder(id);
                (204, Value::Null)
            }
            ("POST", ["mailFolders"]) => self.create(super::ROOT, body),
            ("POST", ["mailFolders", parent, "childFolders"]) => {
                if self.folders.contains_key(*parent) || *parent == super::ROOT {
                    self.create(parent, body)
                } else {
                    gone()
                }
            }
            ("PATCH", ["mailFolders", id]) => {
                let Some(folder) = self.folders.get(*id) else {
                    return gone();
                };
                let (parent, name) = (folder.parent.clone(), text(body, "displayName").unwrap());
                self.place_folder(id, &parent, &name)
            }
            ("POST", ["mailFolders", id, "move"]) => {
                let (Some(folder), Some(to)) = (self.folders.get(*id), self.destination(body))
                else {
                    return gone();
                };
                let name = folder.name.clone();
                self.place_folder(id, &to, &name)
            }
            (_, ["messages", id, "attachments", rest @ ..]) => self
                .write_file(method, id, rest, body)
                .unwrap_or_else(|| refused(405, "ErrorInvalidRequest")),
            _ => self.write_setting(method, &parts, body),
        }
    }

    /// The category list and the senders' overrides.
    fn write_setting(&mut self, method: &str, parts: &[&str], body: &Value) -> Answer {
        match (method, parts) {
            ("POST", ["outlook", "masterCategories"]) => {
                let name = text(body, "displayName").unwrap();
                let taken = self
                    .categories
                    .iter()
                    .any(|(_, known, _)| known.eq_ignore_ascii_case(&name));
                if taken {
                    return refused(409, "ErrorDuplicateCategory");
                }
                let id = format!("cat-{}", self.categories.len() + 1);
                self.categories
                    .push((id.clone(), name, text(body, "color").unwrap()));
                (201, self.category_json(&id))
            }
            ("PATCH", ["outlook", "masterCategories", id]) => {
                let Some(category) = self.categories.iter_mut().find(|(known, ..)| known == id)
                else {
                    return gone();
                };
                category.2 = text(body, "color").unwrap();
                (200, self.category_json(id))
            }
            ("DELETE", ["outlook", "masterCategories", id]) => {
                self.categories.retain(|(known, ..)| known != id);
                (204, Value::Null)
            }
            ("POST", ["inferenceClassification", "overrides"]) => {
                let address = body["senderEmailAddress"]["address"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                let to = text(body, "classifyAs").unwrap();
                self.overrides.insert(address.clone(), to);
                (201, self.override_json(&address))
            }
            ("DELETE", ["inferenceClassification", "overrides", id]) => {
                self.overrides
                    .retain(|address, _| format!("rule-{address}") != *id);
                (204, Value::Null)
            }
            _ => {
                eprintln!(
                    "the made-up server doesn't know {method} /{}",
                    parts.join("/")
                );
                refused(400, "BadRequest")
            }
        }
    }

    pub(super) fn category_json(&self, id: &str) -> Value {
        let (id, name, colour) = self
            .categories
            .iter()
            .find(|(known, ..)| known == id)
            .unwrap();
        json!({"id": id, "displayName": name, "color": colour})
    }

    pub(super) fn override_json(&self, address: &str) -> Value {
        json!({
            "id": format!("rule-{address}"),
            "classifyAs": self.overrides[address],
            "senderEmailAddress": {"name": "", "address": address},
        })
    }

    fn destination(&self, body: &Value) -> Option<String> {
        let to = text(body, "destinationId")?;
        let id = WELL_KNOWN
            .iter()
            .find(|(name, ..)| *name == to)
            .map_or(to, |(_, id, _)| (*id).to_owned());
        (id == super::ROOT || self.folders.contains_key(&id)).then_some(id)
    }

    fn patch_message(&mut self, id: &str, body: &Value) -> Answer {
        if !self.messages.contains_key(id) {
            return gone();
        }
        if self.messages[id].folder == "f-drafts" {
            self.write_draft(id, body);
        }
        if let Some(read) = body.get("isRead").and_then(Value::as_bool) {
            self.change(id, "isRead", |message| message.read = read);
        }
        if let Some(flag) = body.get("flag") {
            let status = text(flag, "flagStatus").unwrap();
            let days = flag.get("dueDateTime").map(|due| {
                let start = flag
                    .get("startDateTime")
                    .expect("Microsoft refuses one alone");
                (start.clone(), due.clone())
            });
            self.change(id, "flag", |message| {
                status.clone_into(&mut message.flag);
                // Days stay with a flag that is set again without them.
                if status != "flagged" {
                    message.days = None;
                } else if days.is_some() {
                    message.days = days;
                }
            });
        }
        if let Some(to) = text(body, "inferenceClassification") {
            self.change(id, "inferenceClassification", |message| {
                message.focused = to == "focused";
            });
        }
        if let Some(names) = body.get("categories") {
            let names: Vec<String> = serde_json::from_value(names.clone()).unwrap();
            self.change(id, "categories", |message| message.categories = names);
        }
        if self.messages[id].folder == "f-drafts" {
            return (200, self.message_json(id, None));
        }
        (200, json!({"id": id}))
    }

    // ----- Drafts -----

    fn add_draft(&mut self, body: &Value) -> String {
        self.created += 1;
        let id = format!("draft-{}", self.created);
        // They are the newest of the mailbox.
        self.add_message(&id, "f-drafts", 2_000_000 + self.created);
        self.write_draft(&id, body);
        id
    }

    /// What a draft is written with; `lastModifiedDateTime` moves on, as it does there.
    fn write_draft(&mut self, id: &str, body: &Value) {
        self.created += 1;
        let modified = super::time(2_000_000 + self.created);
        self.change(id, "subject", |message| {
            if let Some(subject) = text(body, "subject") {
                message.subject = subject;
            }
            // What the user wrote is read; a flag or a category says nothing of that.
            if ["subject", "body"]
                .iter()
                .any(|name| body.get(name).is_some())
            {
                message.read = true;
            }
            let own = &mut message.properties;
            own.insert("lastModifiedDateTime".into(), json!(modified));
            for name in [
                "body",
                "toRecipients",
                "ccRecipients",
                "bccRecipients",
                "singleValueExtendedProperties",
                "internetMessageId",
                WHOLE,
            ] {
                if let Some(value) = body.get(name) {
                    own.insert(name.to_owned(), value.clone());
                }
            }
        });
    }

    /// The draft leaves for Sent Items; one that has gone is not sent again.
    fn send(&mut self, id: &str) -> Answer {
        match self.messages.get(id) {
            None => gone(),
            Some(message) if message.folder != "f-drafts" => refused(400, "ErrorInvalidOperation"),
            Some(_) => {
                self.move_message(id, "f-sent");
                (202, Value::Null)
            }
        }
    }

    fn answer_message(&mut self, id: &str, verb: &str) -> Answer {
        let Some(message) = self.messages.get(id) else {
            return gone();
        };
        let forward = verb == "createForward";
        let sender =
            json!([{"emailAddress": {"name": "Someone", "address": "someone@example.com"}}]);
        let body = json!({
            "subject": format!("{}: {}", if forward { "Fw" } else { "Re" }, message.subject),
            "body": {"contentType": "html", "content": "<p>Exchange's own quote</p>"},
            "toRecipients": if forward { json!([]) } else { sender },
        });
        let files = message.files.clone();
        let new = self.add_draft(&body);
        for file in files {
            // An answer keeps the pictures of the text only.
            if forward || file.content_id.is_some() {
                self.add_file(&new, file);
            }
        }
        (201, self.message_json(&new, None))
    }

    /// The drafts written with a key that `filter` asks for.
    pub(super) fn drafts_with(&self, filter: &str) -> Value {
        let found: Vec<Value> = self
            .messages
            .iter()
            .filter(|(_, message)| {
                let key = message.properties.get("singleValueExtendedProperties");
                let key = key.and_then(|key| key[0]["value"].as_str());
                let name = message.properties.get("internetMessageId");
                let name = name.and_then(Value::as_str);
                key.into_iter().chain(name).any(|one| filter.contains(one))
            })
            .map(|(id, _)| self.message_json(id, None))
            .collect();
        json!({ "value": found })
    }

    /// The messages of a folder that were made elsewhere and given to it whole, the oldest first.
    pub(crate) fn wholes(&self, folder: &str) -> Vec<String> {
        let mut inside: Vec<_> = self
            .messages
            .values()
            .filter(|message| message.folder == folder)
            .collect();
        inside.sort_by_key(|message| message.received);
        let whole = |message: &&super::Message| {
            let whole = message.properties.get(WHOLE)?.as_str()?;
            Some(whole.to_owned())
        };
        inside.iter().filter_map(whole).collect()
    }

    /// The subjects and the HTML of the messages in a folder, the oldest first.
    pub(crate) fn written(&self, folder: &str) -> Vec<(String, String)> {
        let mut inside: Vec<_> = self
            .messages
            .values()
            .filter(|message| message.folder == folder)
            .collect();
        inside.sort_by_key(|message| message.received);
        let html = |message: &&super::Message| {
            let body = message.properties.get("body");
            let html = body.and_then(|body| body["content"].as_str());
            (message.subject.clone(), html.unwrap_or_default().to_owned())
        };
        inside.iter().map(html).collect()
    }

    fn is_taken(&self, parent: &str, name: &str, but: &str) -> bool {
        self.folders.iter().any(|(id, folder)| {
            id != but && folder.parent == parent && folder.name.eq_ignore_ascii_case(name)
        })
    }

    fn create(&mut self, parent: &str, body: &Value) -> Answer {
        let name = text(body, "displayName").unwrap();
        if self.is_taken(parent, &name, "") {
            return refused(409, "ErrorFolderExists");
        }
        self.created += 1;
        let id = format!("made{}", self.created);
        self.add_folder(&id, parent);
        self.change_folder(&id, |folder: &mut Folder| folder.name = name);
        (201, self.folder_json(&id))
    }

    fn place_folder(&mut self, id: &str, parent: &str, name: &str) -> Answer {
        if self.is_taken(parent, name, id) {
            return refused(409, "ErrorFolderExists");
        }
        if self.is_under(parent, id) {
            return refused(400, "ErrorMoveCopyFailed");
        }
        self.change_folder(id, |folder| {
            parent.clone_into(&mut folder.parent);
            name.clone_into(&mut folder.name);
        });
        (200, self.folder_json(id))
    }
}
