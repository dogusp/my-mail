//! The contacts and the organisation's directory of the fake mailbox, once a test opened them ([`State::contacts`],
//! [`State::directory`]).
//!
//! As Microsoft's pages say (`contact-*`, `contactfolder-*`, `user-list`, read 2026-12-23). Where they are silent it does
//! what makes my-mail's work hardest: a changed contact comes with its changed properties alone in a delta round,
//! and a changed name writes over the name shown unless that is sent too.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{Map, Value, json};
use wiremock::http::Method;
use wiremock::{Request, ResponseTemplate};

use super::writes::{Trouble, refused};
use super::{State, error};

type Answer = (u16, Value);

/// The main folder's id.
pub(crate) const MAIN_FOLDER: &str = "contacts-main";
/// Every property Graph has for a contact and what it is when nobody said anything.
fn nothing() -> Map<String, Value> {
    let texts = [
        "assistantName",
        "birthday",
        "businessHomePage",
        "companyName",
        "department",
        "displayName",
        "fileAs",
        "generation",
        "givenName",
        "initials",
        "jobTitle",
        "manager",
        "middleName",
        "mobilePhone",
        "nickName",
        "officeLocation",
        "profession",
        "spouseName",
        "surname",
        "title",
        "yomiCompanyName",
        "yomiGivenName",
        "yomiSurname",
    ];
    let lists = [
        "businessPhones",
        "categories",
        "children",
        "emailAddresses",
        "homePhones",
        "imAddresses",
    ];
    let objects = ["businessAddress", "homeAddress", "otherAddress"];
    let texts = texts.into_iter().map(|name| (name, Value::Null));
    let lists = lists.into_iter().map(|name| (name, json!([])));
    let objects = objects.into_iter().map(|name| (name, json!({})));
    let all = texts
        .chain(lists)
        .chain(objects)
        .chain([("personalNotes", json!(""))]);
    all.map(|(name, value)| (name.to_owned(), value)).collect()
}

struct Contact {
    folder: String,
    properties: Map<String, Value>,
    /// The name the app gave it.
    key: Option<String>,
    version: u64,
    /// In which version each property changed last.
    changed: BTreeMap<String, u64>,
}

/// The fake mailbox's contacts.
pub(crate) struct AddressBook {
    /// Names and parents by id.
    folders: BTreeMap<String, (String, Option<String>)>,
    contacts: BTreeMap<String, Contact>,
    /// What left a folder, and in which version.
    left: Vec<(String, String, u64)>,
    version: u64,
    created: u32,
    /// Rounds that began before this version have expired.
    expired: u64,
    rounds: Vec<(u64, Vec<Value>)>,
}

impl AddressBook {
    fn new() -> Self {
        let main = ("Contacts".to_owned(), None);
        Self {
            folders: BTreeMap::from([(MAIN_FOLDER.to_owned(), main)]),
            contacts: BTreeMap::new(),
            left: Vec::new(),
            version: 1,
            created: 0,
            expired: 0,
            rounds: Vec::new(),
        }
    }

    /// Another folder of contacts, in the main one or in another.
    pub(crate) fn add_folder(&mut self, id: &str, name: &str, parent: &str) {
        let folder = (name.to_owned(), Some(parent.to_owned()));
        self.folders.insert(id.to_owned(), folder);
    }

    /// A contact that was there or that somebody made elsewhere: Graph's own properties. Returns its id.
    pub(crate) fn put(&mut self, folder: &str, contact: &Value) -> String {
        let (status, answer) = self.create(folder, contact);
        assert_eq!(status, 201, "{answer}");
        answer["id"].as_str().unwrap().to_owned()
    }

    /// Somebody changes a contact elsewhere.
    pub(crate) fn change_elsewhere(&mut self, id: &str, changes: &Value) {
        let (status, answer) = self.patch(id, changes);
        assert_eq!(status, 200, "{answer}");
    }

    /// Somebody deletes a contact elsewhere.
    pub(crate) fn remove(&mut self, id: &str) {
        let contact = self.contacts.remove(id).expect("the contact is there");
        self.version += 1;
        self.left
            .push((id.to_owned(), contact.folder, self.version));
    }

    /// Somebody moves a contact to another folder.
    pub(crate) fn move_to(&mut self, id: &str, folder: &str) {
        self.version += 1;
        let contact = self.contacts.get_mut(id).unwrap();
        let from = std::mem::replace(&mut contact.folder, folder.to_owned());
        contact.version = self.version;
        for version in contact.changed.values_mut() {
            *version = self.version;
        }
        self.left.push((id.to_owned(), from, self.version));
    }

    /// Everything given out so far to go on from is worth nothing any more.
    pub(crate) fn expire(&mut self) {
        self.version += 1;
        self.expired = self.version;
    }

    /// How many contacts there are.
    pub(crate) fn count(&self) -> usize {
        self.contacts.len()
    }

    /// Whether there is one with this id.
    pub(crate) fn has(&self, id: &str) -> bool {
        self.contacts.contains_key(id)
    }

    /// The id of the first one who is called this.
    pub(crate) fn named(&self, name: &str) -> Option<String> {
        let is_it = |contact: &Contact| contact.properties.get("displayName") == Some(&json!(name));
        let mut found = self.contacts.iter().filter(|(_, one)| is_it(one));
        found.next().map(|(id, _)| id.clone())
    }

    /// A property as it is at the server, one Graph never shows too.
    pub(crate) fn property(&self, id: &str, name: &str) -> Value {
        let contact = &self.contacts[id];
        contact.properties.get(name).cloned().unwrap_or_default()
    }

    fn json(&self, id: &str) -> Value {
        let contact = &self.contacts[id];
        let mut json: Map<String, Value> = contact
            .properties
            .iter()
            .filter(|(name, _)| !name.starts_with("hidden"))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        json.insert("id".to_owned(), json!(id));
        json.insert(
            "changeKey".to_owned(),
            json!(format!("k{}", contact.version)),
        );
        json.insert("parentFolderId".to_owned(), json!(contact.folder));
        json.insert("createdDateTime".to_owned(), json!("2026-01-01T00:00:00Z"));
        json.insert(
            "lastModifiedDateTime".to_owned(),
            json!("2026-01-01T00:00:00Z"),
        );
        Value::Object(json)
    }

    fn write(&mut self, id: &str, changes: &Value) {
        self.version += 1;
        let version = self.version;
        let contact = self.contacts.get_mut(id).unwrap();
        contact.version = version;
        let mut set = |name: &str, value: Value| {
            contact.properties.insert(name.to_owned(), value);
            contact.changed.insert(name.to_owned(), version);
        };
        for (name, value) in changes.as_object().unwrap() {
            match name.as_str() {
                "singleValueExtendedProperties" => {
                    contact.key = value[0]["value"].as_str().map(str::to_owned);
                }
                "birthday" if value.is_string() => {
                    let day = &value.as_str().unwrap()[..10];
                    set(name, json!(format!("{day}T11:59:00Z")));
                }
                _ => set(name, value.clone()),
            }
        }
        let names = ["givenName", "middleName", "surname"];
        if names.iter().any(|name| changes.get(name).is_some())
            && changes.get("displayName").is_none()
        {
            let parts = names.map(|name| contact.properties[name].as_str().unwrap_or_default());
            let parts: Vec<&str> = parts.into_iter().filter(|part| !part.is_empty()).collect();
            let shown = json!(parts.join(" "));
            contact.properties.insert("displayName".to_owned(), shown);
            contact.changed.insert("displayName".to_owned(), version);
        }
    }

    /// What Outlook would refuse.
    fn refusal(contact: &Value) -> Option<Answer> {
        let most = [
            ("emailAddresses", 3),
            ("imAddresses", 3),
            ("businessPhones", 2),
            ("homePhones", 2),
        ];
        let too_many = |(name, most): (&str, usize)| {
            contact[name]
                .as_array()
                .is_some_and(|list| list.len() > most)
        };
        let unknown = |name: &String| {
            name != "singleValueExtendedProperties"
                && !name.starts_with("hidden")
                && !nothing().contains_key(name)
        };
        let is_wrong = most.into_iter().any(too_many)
            || contact
                .as_object()
                .is_none_or(|contact| contact.keys().any(unknown));
        is_wrong.then(|| refused(400, "RequestBodyRead"))
    }

    fn create(&mut self, folder: &str, contact: &Value) -> Answer {
        if !self.folders.contains_key(folder) {
            return refused(404, "ErrorItemNotFound");
        }
        if let Some(refusal) = Self::refusal(contact) {
            return refusal;
        }
        self.created += 1;
        let id = format!("contact-{}", self.created);
        let changed = nothing()
            .keys()
            .map(|name| (name.clone(), self.version + 1))
            .collect();
        let new = Contact {
            folder: folder.to_owned(),
            properties: nothing(),
            key: None,
            version: 0,
            changed,
        };
        self.contacts.insert(id.clone(), new);
        self.write(&id, contact);
        (201, self.json(&id))
    }

    fn patch(&mut self, id: &str, changes: &Value) -> Answer {
        if !self.contacts.contains_key(id) {
            return refused(404, "ErrorItemNotFound");
        }
        if let Some(refusal) = Self::refusal(changes) {
            return refusal;
        }
        self.write(id, changes);
        (200, self.json(id))
    }

    fn change(&mut self, method: &Method, parts: &[&str], body: &Value) -> Answer {
        let (folder, rest) = match parts {
            ["contacts", rest @ ..] => (None, rest),
            ["contactFolders", folder, "contacts", rest @ ..] => (Some(*folder), rest),
            _ => return refused(405, "ErrorInvalidRequest"),
        };
        let is_there = |id: &str| {
            let contact = self.contacts.get(id);
            contact.is_some_and(|contact| folder.is_none_or(|folder| contact.folder == folder))
        };
        match (method.as_str(), rest) {
            ("POST", []) => self.create(folder.unwrap_or(MAIN_FOLDER), body),
            (_, [id]) if !is_there(id) => refused(404, "ErrorItemNotFound"),
            ("PATCH", [id]) => self.patch(id, body),
            ("DELETE", [id]) => {
                self.remove(id);
                (204, Value::Null)
            }
            _ => refused(405, "ErrorInvalidRequest"),
        }
    }

    /// What changed in a folder since a version: everything the first time.
    fn changes(&self, folder: &str, since: u64) -> Vec<Value> {
        let left: BTreeSet<&String> = self
            .left
            .iter()
            .filter(|(id, from, version)| {
                let is_back = self
                    .contacts
                    .get(id)
                    .is_some_and(|contact| contact.folder == folder);
                from == folder && *version > since && since > 0 && !is_back
            })
            .map(|(id, ..)| id)
            .collect();
        let left = left.into_iter().map(|id| {
            let is_moved = self.contacts.contains_key(id);
            json!({"id": id, "@removed": {"reason": if is_moved { "changed" } else { "deleted" }}})
        });
        let there = self
            .contacts
            .iter()
            .filter(|(_, contact)| contact.folder == folder && contact.version > since);
        let there = there.map(|(id, contact)| {
            let mut json = self.json(id);
            let object = json.as_object_mut().unwrap();
            object.retain(|name, _| {
                contact
                    .changed
                    .get(name)
                    .is_none_or(|version| *version > since)
            });
            json
        });
        left.chain(there).collect()
    }

    fn delta(
        &mut self,
        (base, page): (&str, usize),
        folder: &str,
        query: &HashMap<String, String>,
    ) -> ResponseTemplate {
        let expired = || error(410, "syncStateNotFound");
        let (round, at) = if let Some(token) = query.get("$skiptoken") {
            let (round, at) = token.split_once('-').unwrap();
            (round.parse().unwrap(), at.parse().unwrap())
        } else {
            let since: u64 = query
                .get("$deltatoken")
                .map_or(0, |token| token.parse().unwrap());
            if since > 0 && since < self.expired {
                return expired();
            }
            let items = self.changes(folder, since);
            self.rounds.push((self.version, items));
            (self.rounds.len() - 1, 0)
        };
        let (version, items) = &self.rounds[round];
        if *version < self.expired {
            return expired();
        }
        let end = at + page;
        let some: Vec<&Value> = items.iter().skip(at).take(page).collect();
        let mut body = json!({ "value": some });
        let link = format!("{base}/me/contactFolders/{folder}/contacts/delta");
        if end < items.len() {
            body["@odata.nextLink"] = json!(format!("{link}?$skiptoken={round}-{end}"));
        } else {
            body["@odata.deltaLink"] = json!(format!("{link}?$deltatoken={version}"));
        }
        ResponseTemplate::new(200).set_body_json(body)
    }

    fn read(
        &mut self,
        (base, page): (&str, usize),
        parts: &[&str],
        query: &HashMap<String, String>,
    ) -> ResponseTemplate {
        let answer = |body: Value| ResponseTemplate::new(200).set_body_json(body);
        let gone = || error(404, "ErrorItemNotFound");
        let (folder, rest) = match parts {
            ["contactFolders", rest @ ..] if matches!(rest, [] | [_, "childFolders"]) => {
                let parent = rest.first().map_or(MAIN_FOLDER, |id| *id);
                if !self.folders.contains_key(parent) {
                    return gone();
                }
                let folders = self.folders.iter();
                let inside = folders.filter(|(_, (_, above))| above.as_deref() == Some(parent));
                let inside = inside.map(|(id, (name, above))| {
                    json!({"id": id, "displayName": name, "parentFolderId": above})
                });
                return answer(json!({ "value": inside.collect::<Vec<_>>() }));
            }
            ["contacts", rest @ ..] => (None, rest),
            ["contactFolders", folder, "contacts", rest @ ..] => (Some(*folder), rest),
            _ => return gone(),
        };
        if folder.is_some_and(|folder| !self.folders.contains_key(folder)) {
            return gone();
        }
        let is_in = |contact: &Contact, folder: Option<&str>| {
            folder.is_none_or(|folder| contact.folder == folder)
        };
        match rest {
            ["delta"] => self.delta((base, page), folder.unwrap_or(MAIN_FOLDER), query),
            [id] if self
                .contacts
                .get(*id)
                .is_some_and(|contact| is_in(contact, folder)) =>
            {
                answer(self.json(id))
            }
            [] => {
                let folder = folder.unwrap_or(MAIN_FOLDER);
                let key = query.get("$filter").map(|filter| {
                    let (_, key) = filter.split_once("ep/value eq '").expect("a filter by key");
                    key.trim_end_matches("')").replace("''", "'")
                });
                let top = query.get("$top").map_or(page, |top| top.parse().unwrap());
                let found = self.contacts.iter().filter(|(_, contact)| {
                    contact.folder == folder && (key.is_none() || contact.key == key)
                });
                let found: Vec<Value> = found.take(top).map(|(id, _)| self.json(id)).collect();
                answer(json!({ "value": found }))
            }
            _ => gone(),
        }
    }
}

/// The parts of an address after `/me/`, or after `/`.
pub(super) fn parts_of(path: &str) -> Vec<String> {
    let short = path.trim_start_matches("/v1.0");
    let short = short.strip_prefix("/me").unwrap_or(short);
    let parts = short.split('/').skip(1).map(|part| {
        let pair = format!("x={part}");
        let mut pairs = url::form_urlencoded::parse(pair.as_bytes());
        pairs.next().unwrap().1.into_owned()
    });
    parts.collect()
}

impl State {
    /// The mailbox's contacts, which are there from the first call on.
    pub(crate) fn contacts(&mut self) -> &mut AddressBook {
        self.address_book.get_or_insert_with(AddressBook::new)
    }

    /// The people of the organisation, whose directory can be searched from the first call on: Graph's own
    /// properties of each.
    pub(crate) fn directory(&mut self) -> &mut Vec<Value> {
        self.people.get_or_insert_with(Vec::new)
    }

    /// Answers a request about contacts or the directory; `None` for everything else, and for what no test
    /// opened.
    pub(super) fn answer_people(
        &mut self,
        request: &Request,
        path: &str,
        query: &HashMap<String, String>,
    ) -> Option<ResponseTemplate> {
        if path == "/v1.0/users" && request.method == Method::GET {
            let people = self.people.as_ref()?;
            return Some(search(people, &self.base, request, query));
        }
        let parts = parts_of(path);
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        if !path.starts_with("/v1.0/me/") || !matches!(parts[0], "contacts" | "contactFolders") {
            return None;
        }
        self.address_book.as_ref()?;
        if request.method == Method::GET {
            let (base, page) = (self.base.clone(), self.page);
            return Some(self.contacts().read((&base, page), &parts, query));
        }
        Some(self.write_or_fail(request, path, |state, body| {
            state.contacts().change(&request.method, &parts, body)
        }))
    }

    /// A write: noted, and done unless a test wants it to go wrong.
    pub(super) fn write_or_fail(
        &mut self,
        request: &Request,
        path: &str,
        change: impl FnOnce(&mut Self, &Value) -> Answer,
    ) -> ResponseTemplate {
        let said = format!("{} {}", request.method, path.trim_start_matches("/v1.0"));
        self.writes.push(said.clone());
        let faults = &mut self.write_faults;
        let trouble = faults
            .iter_mut()
            .find(|fault| fault.times > 0 && said.contains(&fault.part))
            .map(|fault| {
                fault.times -= 1;
                fault.trouble
            });
        let body = serde_json::from_slice(&request.body).unwrap_or_default();
        let (status, answer) = match trouble {
            Some(Trouble::Refused(status, code)) => refused(status, code),
            Some(Trouble::DoneButFailed | Trouble::DoneAndNowhere) => {
                change(self, &body);
                refused(500, "ErrorInternalServerError")
            }
            None => change(self, &body),
        };
        let template = ResponseTemplate::new(status);
        if answer.is_null() {
            template
        } else {
            template.set_body_json(answer)
        }
    }
}

/// `$search="displayName:…" OR "mail:…"`: names by the beginnings of their words, addresses by theirs.
fn search(
    people: &[Value],
    base: &str,
    request: &Request,
    query: &HashMap<String, String>,
) -> ResponseTemplate {
    let level = request.headers.get("ConsistencyLevel");
    if level.is_none_or(|level| level != "eventual") {
        return error(400, "Request_UnsupportedQuery");
    }
    let clause = |name: &str| {
        let (_, rest) = query.get("$search")?.split_once(&format!("\"{name}:"))?;
        Some(rest.split_once('"').unwrap().0.to_lowercase())
    };
    let (Some(name), Some(mail)) = (clause("displayName"), clause("mail")) else {
        return error(400, "Request_UnsupportedQuery");
    };
    let fits = |person: &&Value| {
        let shown = person["displayName"]
            .as_str()
            .unwrap_or_default()
            .to_lowercase();
        let has = |word: &str| shown.split_whitespace().any(|part| part.starts_with(word));
        name.split_whitespace().all(has)
            || person["mail"]
                .as_str()
                .is_some_and(|address| address.to_lowercase().starts_with(&mail))
    };
    let top: usize = query["$top"].parse().unwrap();
    let found: Vec<&Value> = people.iter().filter(fits).collect();
    let from: usize = query
        .get("$skiptoken")
        .map_or(0, |from| from.parse().unwrap());
    let some: Vec<_> = found.iter().skip(from).take(top).collect();
    let mut body = json!({"@odata.count": found.len(), "value": some});
    if found.len() > from + top {
        let mut url = request.url.clone();
        let kept = query.iter().filter(|(name, _)| *name != "$skiptoken");
        url.query_pairs_mut()
            .clear()
            .extend_pairs(kept)
            .append_pair("$skiptoken", &(from + top).to_string());
        let next = format!("{base}/users?{}", url.query().unwrap());
        body["@odata.nextLink"] = json!(next);
    }
    ResponseTemplate::new(200).set_body_json(body)
}
