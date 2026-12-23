//! The files of the fake mailbox's messages: attached in one request or in an upload session, listed,
//! read and removed. As Microsoft's pages say: `message-post-attachments`,
//! `attachment-createuploadsession`, `attachment-delete`, `attachment-get`.

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};
use wiremock::{Request, ResponseTemplate};

use super::{State, error};

/// A file on a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileOn {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) media: String,
    /// A picture in the text has one.
    pub(crate) content_id: Option<String>,
    pub(crate) bytes: Vec<u8>,
}

/// A file on its way up, in ranges.
struct Session {
    message: String,
    file: FileOn,
    size: usize,
}

/// Every message's files, and those on their way.
#[derive(Default)]
pub(super) struct Files {
    sessions: Vec<(String, Session)>,
    created: u32,
    /// How long one range takes.
    range: Duration,
}

type Answer = (u16, Value);

fn described(message: &Value) -> FileOn {
    let text = |name: &str| message[name].as_str().map(str::to_owned);
    FileOn {
        id: String::new(),
        name: text("name").unwrap(),
        media: text("contentType").unwrap_or_else(|| "application/octet-stream".to_owned()),
        content_id: text("contentId"),
        bytes: Vec::new(),
    }
}

/// A list of files, as Graph gives it.
pub(super) fn list_json(files: &[FileOn]) -> Value {
    let files = files.iter().map(|file| {
        json!({
            "@odata.type": "#microsoft.graph.fileAttachment",
            "id": file.id,
            "name": file.name,
            "contentType": file.media,
            // Exchange counts the attachment's own properties too.
            "size": file.bytes.len() + 90,
            "isInline": file.content_id.is_some(),
            "contentId": file.content_id,
        })
    });
    json!({ "value": files.collect::<Vec<_>>() })
}

/// The content of one of them.
pub(super) fn content(files: &[FileOn], id: &str) -> ResponseTemplate {
    match files.iter().find(|file| file.id == id) {
        Some(file) => ResponseTemplate::new(200).set_body_raw(file.bytes.clone(), &file.media),
        None => error(404, "ErrorItemNotFound"),
    }
}

impl State {
    /// Puts a file on a message, as it arrived with it.
    pub(crate) fn add_file(&mut self, message: &str, mut file: FileOn) -> String {
        self.files.created += 1;
        file.id = format!("file-{}", self.files.created);
        let id = file.id.clone();
        let Some(file) = self.add_event_file(message, file) else {
            return id;
        };
        self.change(message, "hasAttachments", |message| {
            message.files.push(file);
        });
        id
    }

    /// Every range of an upload takes this long.
    pub(crate) fn ranges_take(&mut self, time: Duration) {
        self.files.range = time;
    }

    /// The names of the files on the messages of a folder.
    pub(crate) fn files_in(&self, folder: &str) -> Vec<String> {
        self.messages
            .values()
            .filter(|message| message.folder == folder)
            .flat_map(|message| message.files.iter().map(|file| file.name.clone()))
            .collect()
    }

    pub(super) fn files_json(&self, message: &str) -> Value {
        list_json(&self.messages[message].files)
    }

    /// The content of a file (`…/$value`).
    pub(super) fn file_content(&self, message: &str, id: &str) -> ResponseTemplate {
        content(&self.messages[message].files, id)
    }

    /// A change of a message's files; `None` when `rest` is not about them.
    pub(super) fn write_file(
        &mut self,
        method: &str,
        message: &str,
        rest: &[&str],
        body: &Value,
    ) -> Option<Answer> {
        let gone = || super::writes::refused(404, "ErrorItemNotFound");
        let Some(on) = self.messages.get(message) else {
            return Some(gone());
        };
        // What was sent keeps its files as they are.
        let is_draft = on.folder == "f-drafts";
        Some(match (method, rest) {
            _ if !is_draft => super::writes::refused(400, "ErrorInvalidOperation"),
            ("POST", []) => self.take_file(message, body),
            ("POST", ["createUploadSession"]) => self.open_upload(message, body),
            ("DELETE", [id]) => {
                if !on.files.iter().any(|file| file.id == *id) {
                    return Some(gone());
                }
                self.change(message, "hasAttachments", |message| {
                    message.files.retain(|file| file.id != *id);
                });
                (204, Value::Null)
            }
            _ => return None,
        })
    }

    /// A file in one request, for a message or an event.
    pub(super) fn take_file(&mut self, onto: &str, body: &Value) -> Answer {
        let mut file = described(body);
        file.bytes = BASE64
            .decode(body["contentBytes"].as_str().unwrap())
            .unwrap();
        let name = file.name.clone();
        let id = self.add_file(onto, file);
        let kind = "#microsoft.graph.fileAttachment";
        (201, json!({"@odata.type": kind, "id": id, "name": name}))
    }

    /// A new upload session, for a message or an event.
    pub(super) fn open_upload(&mut self, onto: &str, body: &Value) -> Answer {
        let item = &body["AttachmentItem"];
        let size = usize::try_from(item["size"].as_u64().unwrap()).unwrap();
        self.files.created += 1;
        let session = format!("session-{}", self.files.created);
        let url = format!("{}/upload/{session}", self.base);
        self.files.sessions.push((
            session,
            Session {
                message: onto.to_owned(),
                file: described(item),
                size,
            },
        ));
        (201, json!({ "uploadUrl": url }))
    }

    /// A range of a file, or the end of an upload that is not wished any more.
    pub(super) fn upload(&mut self, id: &str, request: &Request) -> ResponseTemplate {
        assert!(
            !request.headers.contains_key("authorization"),
            "the access token is not for the upload's server"
        );
        let Some(place) = self.files.sessions.iter().position(|(own, _)| own == id) else {
            return error(404, "ErrorItemNotFound");
        };
        if request.method == wiremock::http::Method::DELETE {
            self.files.sessions.remove(place);
            return ResponseTemplate::new(204);
        }
        let range = request.headers["content-range"].to_str().unwrap();
        let start = range.trim_start_matches("bytes ").split('-').next();
        let start: usize = start.unwrap().parse().unwrap();
        let session = &mut self.files.sessions[place].1;
        let here = session.file.bytes.len();
        if start != here {
            return error(416, "ErrorInvalidRange");
        }
        session.file.bytes.extend_from_slice(&request.body);
        let here = session.file.bytes.len();
        let answer = if here < session.size {
            ResponseTemplate::new(200)
                .set_body_json(json!({"nextExpectedRanges": [here.to_string()]}))
        } else {
            let (_, Session { message, file, .. }) = self.files.sessions.remove(place);
            let base = self.base.clone();
            let file = self.add_file(&message, file);
            let location = format!("{base}/me/messages('{message}')/attachments('{file}')");
            ResponseTemplate::new(201).insert_header("Location", location)
        };
        answer.set_delay(self.files.range)
    }
}
