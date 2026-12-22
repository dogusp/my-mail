//! What the fake mailbox does when it is asked to change something: messages (alone and in
//! `$batch`), folders, categories and the senders of Focused and Other. Statuses and codes as in
//! Microsoft's reference.

use serde_json::{Value, json};
use wiremock::{Request, ResponseTemplate};

use super::{Folder, State, WELL_KNOWN};

/// How one request of a batch goes wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trouble {
    /// It is answered with this, and not done.
    Refused(u16, &'static str),
    /// It is done, and answered as if it had failed.
    DoneButFailed,
}

/// The next `times` writes whose method and path contain `part` go wrong.
#[derive(Debug, Clone)]
pub(crate) struct WriteFault {
    pub(crate) part: String,
    pub(crate) times: u32,
    pub(crate) trouble: Trouble,
}

type Answer = (u16, Value);

fn refused(status: u16, code: &str) -> Answer {
    (
        status,
        json!({"error": {"code": code, "message": "A made-up message."}}),
    )
}

fn gone() -> Answer {
    refused(404, "ErrorItemNotFound")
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
        let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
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
                let (status, body) = self.write(method, url, &one["body"]);
                json!({"id": one["id"], "status": status, "body": body})
            })
            .collect();
        ResponseTemplate::new(200).set_body_json(json!({ "responses": responses }))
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
        match trouble {
            Some(Trouble::Refused(status, code)) => refused(status, code),
            Some(Trouble::DoneButFailed) => {
                self.do_write(method, path, body);
                refused(500, "ErrorInternalServerError")
            }
            None => self.do_write(method, path, body),
        }
    }

    fn do_write(&mut self, method: &str, path: &str, body: &Value) -> Answer {
        let me = path.strip_prefix("/me/").unwrap();
        let decoded: Vec<String> = me
            .split('/')
            .map(|part| {
                url::form_urlencoded::parse(format!("x={part}").as_bytes())
                    .next()
                    .unwrap()
                    .1
                    .into_owned()
            })
            .collect();
        let parts: Vec<&str> = decoded.iter().map(String::as_str).collect();
        match (method, parts.as_slice()) {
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
                self.delete(id);
                self.destroyed.push((*id).to_owned());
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
            ("POST", ["mailFolders", id, "permanentDelete"]) => {
                if !self.folders.contains_key(*id) {
                    return gone();
                }
                self.remove_folder(id);
                (204, Value::Null)
            }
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
            _ => refused(400, "BadRequest"),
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
        (200, json!({"id": id}))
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
