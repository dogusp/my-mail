//! The rules of the fake mailbox's Inbox, once a test opened them ([`State::rules`]). They are kept, not run.
//!
//! As Microsoft's pages say (`messagerule*`, `mailfolder-*-messagerules`, read 2026-12-23): words come back in capitals, as in
//! the example there, and a changed part is written whole. Where they are silent: giving a rule a place moves no
//! other, and a rule whose folder is gone is in error.

use serde_json::{Value, json};
use wiremock::http::Method;
use wiremock::{Request, ResponseTemplate};

use super::people::parts_of;
use super::writes::refused;
use super::{State, error};

type Answer = (u16, Value);

/// The fake mailbox's rules.
#[derive(Default)]
pub(crate) struct Rules {
    rules: Vec<Value>,
    created: u32,
}

impl Rules {
    /// A rule somebody made elsewhere: Graph's own properties. Returns its id.
    pub(crate) fn put(&mut self, rule: &Value) -> String {
        self.created += 1;
        let id = format!("rule-{}", self.created);
        let mut new = json!({
            "id": id, "displayName": "", "sequence": self.created, "isEnabled": true, "isReadOnly": false,
            "conditions": null, "exceptions": null, "actions": null
        });
        set(&mut new, rule);
        self.rules.push(new);
        id
    }

    /// Somebody changes a rule elsewhere.
    pub(crate) fn change_elsewhere(&mut self, id: &str, changes: &Value) {
        set(
            self.rules.iter_mut().find(|rule| rule["id"] == id).unwrap(),
            changes,
        );
    }

    /// Somebody deletes a rule elsewhere.
    pub(crate) fn remove(&mut self, id: &str) {
        self.rules.retain(|rule| rule["id"] != id);
    }

    /// How many rules there are.
    pub(crate) fn count(&self) -> usize {
        self.rules.len()
    }

    fn change(&mut self, method: &Method, id: Option<&str>, body: &Value) -> Answer {
        let known = [
            "displayName",
            "sequence",
            "isEnabled",
            "conditions",
            "exceptions",
            "actions",
        ];
        let object = body.as_object();
        if object.is_some_and(|body| body.keys().any(|name| !known.contains(&name.as_str()))) {
            return refused(400, "RequestBodyRead");
        }
        let Some(id) = id else {
            let is_whole = ["displayName", "sequence", "actions"]
                .iter()
                .all(|name| body.get(name).is_some_and(|value| !value.is_null()));
            if method != Method::POST || !is_whole {
                return refused(400, "ErrorInvalidRequest");
            }
            self.put(body);
            return (201, self.rules.last().unwrap().clone());
        };
        let Some(at) = self.rules.iter().position(|rule| rule["id"] == id) else {
            return refused(404, "ErrorItemNotFound");
        };
        if self.rules[at]["isReadOnly"] == true {
            return refused(403, "ErrorAccessDenied");
        }
        if method == Method::DELETE {
            self.rules.remove(at);
            return (204, Value::Null);
        }
        set(&mut self.rules[at], body);
        (200, self.rules[at].clone())
    }
}

fn set(rule: &mut Value, changes: &Value) {
    for (name, value) in changes.as_object().unwrap() {
        rule[name] = if matches!(name.as_str(), "conditions" | "exceptions") {
            capitals(value)
        } else {
            value.clone()
        };
    }
}

/// The words of conditions in capitals; categories, people and names of values stay.
fn capitals(tests: &Value) -> Value {
    let mut tests = tests.clone();
    for (name, value) in tests.as_object_mut().into_iter().flatten() {
        if let (true, Some(words)) = (name.ends_with("Contains"), value.as_array_mut()) {
            for word in words {
                *word = json!(word.as_str().unwrap().to_uppercase());
            }
        }
    }
    tests
}

impl State {
    /// The mailbox's rules, which are there from the first call on.
    pub(crate) fn rules(&mut self) -> &mut Rules {
        self.rules.get_or_insert_with(Rules::default)
    }

    /// Answers a request about rules; `None` for everything else, and as long as no test opened them.
    pub(super) fn answer_rules(
        &mut self,
        request: &Request,
        path: &str,
    ) -> Option<ResponseTemplate> {
        self.rules.as_ref()?;
        let parts = parts_of(path);
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        let ["mailFolders", "inbox", "messageRules", rest @ ..] = &parts[..] else {
            return None;
        };
        let id = rest.first().copied();
        if request.method != Method::GET {
            return Some(self.write_or_fail(request, path, |state, body| {
                let (status, mut rule) = state.rules().change(&request.method, id, body);
                state.judge(&mut rule);
                (status, rule)
            }));
        }
        let mut rules = self.rules().rules.clone();
        for rule in &mut rules {
            self.judge(rule);
        }
        Some(match id {
            None => ResponseTemplate::new(200).set_body_json(json!({ "value": rules })),
            Some(id) => rules.iter().find(|rule| rule["id"] == id).map_or_else(
                || error(404, "ErrorItemNotFound"),
                |rule| ResponseTemplate::new(200).set_body_json(rule),
            ),
        })
    }

    /// Says whether a rule is in error: its folder is gone.
    fn judge(&self, rule: &mut Value) {
        if rule.get("sequence").is_some() {
            let folders =
                ["moveToFolder", "copyToFolder"].map(|name| rule["actions"][name].clone());
            let is_gone = |folder: &Value| {
                folder
                    .as_str()
                    .is_some_and(|folder| !self.folders.contains_key(folder))
            };
            rule["hasError"] = json!(folders.iter().any(is_gone));
        }
    }
}
