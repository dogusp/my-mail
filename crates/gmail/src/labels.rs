//! The mailbox itself and its labels: Gmail's folders, categories and marks in one.

use my_mail_model::EmailAddress;
use serde_json::{Value, json};

use crate::GmailEndpoint;
use crate::client::{Call, GmailClient, Repeat};
use crate::error::GmailError;
use crate::ids::{HistoryId, LabelId, SystemLabel};
use crate::messages::number;
use crate::multipart::BatchRequest;
use crate::text;
use crate::tokens::AccessTokens;

/// The most labels read: "You can create up to 5,000 labels"
/// (<https://support.google.com/mail/answer/118708>).
const MAX_LABELS: usize = 20_000;
/// The longest name of a label sent or read, in characters. Where Gmail's own limit is, no page
/// says; it refuses what is too long.
const MAX_NAME_CHARS: usize = 1_000;

/// The colours a label may have, as `0xRRGGBB`: "Only the following predefined set of color values
/// are allowed" (`LabelColor`, in the discovery document of 2026-12-01). They are the same for the
/// text and the background.
#[expect(
    clippy::unreadable_literal,
    reason = "a colour is read as six digits, not in groups of four"
)]
pub const LABEL_COLORS: &[u32] = &[
    0x000000, 0x434343, 0x666666, 0x999999, 0xcccccc, 0xefefef, 0xf3f3f3, 0xffffff, 0xfb4c2f,
    0xffad47, 0xfad165, 0x16a766, 0x43d692, 0x4a86e8, 0xa479e2, 0xf691b3, 0xf6c5be, 0xffe6c7,
    0xfef1d1, 0xb9e4d0, 0xc6f3de, 0xc9daf8, 0xe4d7f5, 0xfcdee8, 0xefa093, 0xffd6a2, 0xfce8b3,
    0x89d3b2, 0xa0eac9, 0xa4c2f4, 0xd0bcf1, 0xfbc8d9, 0xe66550, 0xffbc6b, 0xfcda83, 0x44b984,
    0x68dfa9, 0x6d9eeb, 0xb694e8, 0xf7a7c0, 0xcc3a21, 0xeaa041, 0xf2c960, 0x149e60, 0x3dc789,
    0x3c78d8, 0x8e63ce, 0xe07798, 0xac2b16, 0xcf8933, 0xd5ae49, 0x0b804b, 0x2a9c68, 0x285bac,
    0x653e9b, 0xb65775, 0x822111, 0xa46a21, 0xaa8831, 0x076239, 0x1a764d, 0x1c4587, 0x41236d,
    0x83334c, 0x464646, 0xe7e7e7, 0x0d3472, 0xb6cff5, 0x0d3b44, 0x98d7e4, 0x3d188e, 0xe3d7ff,
    0x711a36, 0xfbd3e0, 0x8a1c0a, 0xf2b2a8, 0x7a2e0b, 0xffc8af, 0x7a4706, 0xffdeb5, 0x594c05,
    0xfbe983, 0x684e07, 0xfdedc1, 0x0b4f30, 0xb3efd3, 0x04502e, 0xa2dcc1, 0xc2c2c2, 0x4986e7,
    0x2da2bb, 0xb99aff, 0x994a64, 0xf691b2, 0xff7537, 0xffad46, 0x662e37, 0xebdbde, 0xcca6ac,
    0x094228, 0x42d692, 0x16a765, 0x757575, 0x1e53b8, 0x007286, 0x7858c3, 0xc2185b, 0xd93025,
    0x54240e, 0x633e04, 0x521d28, 0x202124, 0x083018,
];

/// Whose mailbox it is and where it stands.
#[derive(Clone, PartialEq, Eq)]
pub struct Profile {
    /// The account's address.
    pub address: EmailAddress,
    /// About how many messages it has.
    pub messages: Option<u64>,
    /// About how many conversations it has.
    pub threads: Option<u64>,
    /// "The ID of the mailbox's current history record": a cursor from now on.
    pub history_id: HistoryId,
}

impl std::fmt::Debug for Profile {
    /// Without the address.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Profile")
            .field("messages", &self.messages)
            .field("threads", &self.threads)
            .field("history_id", &self.history_id)
            .finish_non_exhaustive()
    }
}

impl Profile {
    fn parse(value: &Value) -> Result<Self, &'static str> {
        Ok(Self {
            address: value["emailAddress"]
                .as_str()
                .and_then(|address| address.parse().ok())
                .ok_or("the profile has no address")?,
            messages: number(&value["messagesTotal"]),
            threads: number(&value["threadsTotal"]),
            history_id: number(&value["historyId"])
                .map(HistoryId::new)
                .ok_or("the profile has no history id")?,
        })
    }
}

/// The two colours of a label. Gmail takes them only together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LabelColor {
    text: u32,
    background: u32,
}

impl LabelColor {
    /// These two colours (`0xRRGGBB`), when Gmail has both ([`LABEL_COLORS`]).
    #[must_use]
    pub fn new(text: u32, background: u32) -> Option<Self> {
        (LABEL_COLORS.contains(&text) && LABEL_COLORS.contains(&background))
            .then_some(Self { text, background })
    }

    /// The colour of the text.
    #[must_use]
    pub fn text(self) -> u32 {
        self.text
    }

    /// The colour behind it.
    #[must_use]
    pub fn background(self) -> u32 {
        self.background
    }

    /// Any colours Gmail answers with are taken, also ones it added since.
    fn parse(value: &Value) -> Option<Self> {
        let color = |field: &str| {
            let digits = value[field].as_str()?.strip_prefix('#')?;
            (digits.len() == 6 && digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
                .then(|| u32::from_str_radix(digits, 16).ok())
                .flatten()
        };
        Some(Self {
            text: color("textColor")?,
            background: color("backgroundColor")?,
        })
    }

    fn json(self) -> Value {
        json!({
            "textColor": format!("#{:06x}", self.text),
            "backgroundColor": format!("#{:06x}", self.background),
        })
    }
}

/// When a label is shown in the list of labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LabelVisibility {
    /// Always.
    #[default]
    Shown,
    /// Only while it has unread messages.
    ShownIfUnread,
    /// Never.
    Hidden,
}

impl LabelVisibility {
    fn as_str(self) -> &'static str {
        match self {
            Self::Shown => "labelShow",
            Self::ShownIfUnread => "labelShowIfUnread",
            Self::Hidden => "labelHide",
        }
    }

    fn parse(value: &Value) -> Self {
        [Self::ShownIfUnread, Self::Hidden]
            .into_iter()
            .find(|known| value.as_str() == Some(known.as_str()))
            .unwrap_or_default()
    }
}

/// How many messages a label has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LabelCounts {
    /// Messages in all.
    pub messages: u64,
    /// Unread ones.
    pub unread: u64,
    /// Conversations in all.
    pub threads: u64,
    /// Conversations with an unread message.
    pub unread_threads: u64,
}

/// A label.
#[derive(Clone, PartialEq, Eq)]
pub struct Label {
    /// Its id.
    pub id: LabelId,
    /// Its name, for one line. A `/` puts it below another label (`Work/Plans`). Gmail names its
    /// own in capitals: my-mail has names of its own for them ([`Label::system`]).
    pub name: String,
    /// Whether it is Gmail's own: then it cannot be changed or deleted.
    pub is_system: bool,
    /// When the list of labels shows it.
    pub visibility: LabelVisibility,
    /// Its colours, when it has some.
    pub color: Option<LabelColor>,
    /// Its counts; only [`GmailClient::label_counts`] asks for them.
    pub counts: Option<LabelCounts>,
}

impl std::fmt::Debug for Label {
    /// Without the name, which is the user's.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Label")
            .field("id", &self.id)
            .field("is_system", &self.is_system)
            .field("visibility", &self.visibility)
            .field("color", &self.color)
            .field("counts", &self.counts)
            .finish_non_exhaustive()
    }
}

impl Label {
    /// Which of Gmail's own it is, if my-mail knows it.
    #[must_use]
    pub fn system(&self) -> Option<SystemLabel> {
        self.id.system().filter(|_| self.is_system)
    }

    fn parse(value: &Value) -> Result<Self, &'static str> {
        let id = value["id"]
            .as_str()
            .and_then(LabelId::new)
            .ok_or("a label in the answer has no usable id")?;
        let name = text::one_line(value["name"].as_str().unwrap_or_default(), MAX_NAME_CHARS);
        let count = |field: &str| number(&value[field]);
        Ok(Self {
            is_system: match value["type"].as_str() {
                Some(kind) => kind == "system",
                None => id.system().is_some(),
            },
            name: if name.is_empty() {
                id.as_str().to_owned()
            } else {
                name
            },
            visibility: LabelVisibility::parse(&value["labelListVisibility"]),
            color: LabelColor::parse(&value["color"]),
            counts: count("messagesTotal").map(|messages| LabelCounts {
                messages,
                unread: count("messagesUnread").unwrap_or(0),
                threads: count("threadsTotal").unwrap_or(0),
                unread_threads: count("threadsUnread").unwrap_or(0),
            }),
            id,
        })
    }
}

/// What to change of a label; what is not said stays.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct LabelEdit {
    name: Option<String>,
    color: Option<LabelColor>,
    visibility: Option<LabelVisibility>,
}

impl std::fmt::Debug for LabelEdit {
    /// Without the name.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LabelEdit")
            .field("name", &self.name.is_some())
            .field("color", &self.color)
            .field("visibility", &self.visibility)
            .finish()
    }
}

impl LabelEdit {
    /// Nothing yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Another name. The labels below it (`Name/…`) keep theirs: rename each.
    #[must_use]
    pub fn name(mut self, name: &str) -> Self {
        self.name = Some(name.to_owned());
        self
    }

    /// Other colours.
    #[must_use]
    pub fn color(mut self, color: LabelColor) -> Self {
        self.color = Some(color);
        self
    }

    /// Shown at other times.
    #[must_use]
    pub fn visibility(mut self, visibility: LabelVisibility) -> Self {
        self.visibility = Some(visibility);
        self
    }

    fn json(&self) -> Result<Value, GmailError> {
        let mut body = serde_json::Map::new();
        if let Some(name) = &self.name {
            let clean = text::one_line(name, usize::MAX);
            if clean.is_empty() || clean.split('/').any(|piece| piece.trim().is_empty()) {
                return Err(GmailError::InvalidInput("a label needs a name"));
            }
            if clean.chars().count() > MAX_NAME_CHARS {
                return Err(GmailError::InvalidInput(
                    "the name of the label is too long",
                ));
            }
            body.insert("name".to_owned(), clean.into());
        }
        if let Some(color) = self.color {
            body.insert("color".to_owned(), color.json());
        }
        if let Some(visibility) = self.visibility {
            body.insert("labelListVisibility".to_owned(), visibility.as_str().into());
        }
        Ok(Value::Object(body))
    }
}

/// `400 Invalid label name` is what a label with the name of one of Gmail's gets; it is as taken as
/// any.
fn user_label(id: &LabelId) -> Result<(), GmailError> {
    if id.system().is_some() {
        return Err(GmailError::InvalidInput(
            "Gmail's own labels cannot be changed",
        ));
    }
    Ok(())
}

impl<T: AccessTokens> GmailClient<T> {
    /// Whose mailbox it is and where it stands. One quota unit.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`].
    pub async fn profile(&self) -> Result<Profile, GmailError> {
        self.json(&Call::get(self.me(["profile"]), 1))
            .await?
            .read(Profile::parse)
    }

    /// Every label, Gmail's own included, without counts. One quota unit.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`].
    pub async fn labels(&self) -> Result<Vec<Label>, GmailError> {
        self.json(&Call::get(self.me(["labels"]), 1))
            .await?
            .read(|value| {
                let labels = value["labels"].as_array().map_or(&[][..], Vec::as_slice);
                if labels.len() > MAX_LABELS {
                    return Err("there are too many labels");
                }
                labels.iter().map(Label::parse).collect()
            })
    }

    /// These labels with their counts, in the order asked; `None` for one that is gone. One quota
    /// unit each, in batches.
    ///
    /// # Errors
    ///
    /// The first failure.
    pub async fn label_counts(&self, ids: &[LabelId]) -> Result<Vec<Option<Label>>, GmailError> {
        let requests: Vec<BatchRequest> = ids
            .iter()
            .map(|id| BatchRequest {
                method: "GET",
                path: GmailEndpoint::path_in_batch(&self.me(["labels", id.as_str()])),
                json: None,
            })
            .collect();
        self.batch(&requests, 1)
            .await?
            .into_iter()
            .map(|answer| match answer {
                Ok(answer) => answer.read(Label::parse).map(Some),
                Err(error) if error.is_not_found() => Ok(None),
                Err(error) => Err(error),
            })
            .collect()
    }

    /// Makes a label. Five quota units.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`]; [`GmailError::AlreadyExists`] for a name that is taken. After
    /// [`GmailError::OutcomeUnknown`] look for the name in [`GmailClient::labels`].
    pub async fn create_label(&self, label: &LabelEdit) -> Result<Label, GmailError> {
        if label.name.is_none() {
            return Err(GmailError::InvalidInput("a label needs a name"));
        }
        let call = Call::post(self.me(["labels"]), Repeat::Never, 5).json(&label.json()?);
        self.json(&call).await?.read(Label::parse)
    }

    /// Changes a label of the user's. Five quota units.
    ///
    /// # Errors
    ///
    /// As [`GmailClient::create_label`]; [`GmailError::NotFound`] when it is gone.
    pub async fn edit_label(&self, id: &LabelId, edit: &LabelEdit) -> Result<Label, GmailError> {
        user_label(id)?;
        let call = Call::patch(self.me(["labels", id.as_str()]), 5).json(&edit.json()?);
        self.json(&call).await?.read(Label::parse)
    }

    /// Deletes a label of the user's and takes it off every message; the messages stay. Five quota
    /// units. One that is gone already is no error.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`] but "not found".
    pub async fn delete_label(&self, id: &LabelId) -> Result<(), GmailError> {
        user_label(id)?;
        match self
            .done(&Call::delete(self.me(["labels", id.as_str()]), 5))
            .await
        {
            Err(error) if error.is_not_found() => Ok(()),
            done => done,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_is_read() {
        let profile = Profile::parse(&json!({
            "emailAddress": "ada@example.com", "messagesTotal": 12, "threadsTotal": 5, "historyId": "77"
        }))
        .unwrap();
        assert_eq!(profile.history_id, HistoryId::new(77));
        assert_eq!((profile.messages, profile.threads), (Some(12), Some(5)));
        assert!(!format!("{profile:?}").contains("ada"));
        for bad in [
            json!({"historyId": "1"}),
            json!({"emailAddress": "", "historyId": "1"}),
            json!({"emailAddress": "ada@example.com"}),
        ] {
            assert!(Profile::parse(&bad).is_err());
        }
    }

    #[test]
    fn labels_are_read() {
        let label = Label::parse(&json!({
            "id": "Label_2", "name": "Work/\nPlans", "type": "user",
            "labelListVisibility": "labelShowIfUnread", "messageListVisibility": "show",
            "color": {"textColor": "#ffffff", "backgroundColor": "#4A86E8"},
            "messagesTotal": 3, "messagesUnread": 1, "threadsTotal": 2, "threadsUnread": 1,
        }))
        .unwrap();
        assert_eq!(label.name, "Work/ Plans");
        assert_eq!(label.system(), None);
        assert_eq!(label.visibility, LabelVisibility::ShownIfUnread);
        assert_eq!(label.color, LabelColor::new(0xff_ffff, 0x4a_86e8));
        assert_eq!(label.counts.unwrap().unread, 1);
        assert!(!format!("{label:?}").contains("Work"));

        let inbox =
            Label::parse(&json!({"id": "INBOX", "name": "INBOX", "type": "system"})).unwrap();
        assert_eq!(inbox.system(), Some(SystemLabel::Inbox));
        assert_eq!((inbox.counts, inbox.color), (None, None));
        let bare = Label::parse(&json!({"id": "STARRED", "color": {"textColor": "red"}})).unwrap();
        assert!(bare.is_system);
        assert_eq!(bare.name, "STARRED");
        assert!(Label::parse(&json!({"name": "x"})).is_err());
    }

    #[test]
    fn only_gmails_colours_are_sent() {
        assert_eq!(LABEL_COLORS.len(), 113);
        assert_eq!(LabelColor::new(0xff_ffff, 0x12_3456), None);
        let color = LabelColor::new(0x07_6239, 0x00_0000).unwrap();
        assert_eq!((color.text(), color.background()), (0x07_6239, 0));
        assert_eq!(
            color.json(),
            json!({"textColor": "#076239", "backgroundColor": "#000000"})
        );
        for odd in ["#+12345", "#12345", "123456", "#1234567"] {
            let value = json!({"textColor": odd, "backgroundColor": "#000000"});
            assert_eq!(LabelColor::parse(&value), None, "{odd}");
        }
    }

    #[test]
    fn an_edit_says_only_what_changes() {
        assert_eq!(LabelEdit::new().json().unwrap(), json!({}));
        assert_eq!(
            LabelEdit::new()
                .name(" Work / Plans\n")
                .visibility(LabelVisibility::Hidden)
                .json()
                .unwrap(),
            json!({"name": "Work / Plans", "labelListVisibility": "labelHide"})
        );
        for bad in ["", " ", "/a", "a//b", "a/", &"x".repeat(MAX_NAME_CHARS + 1)] {
            assert!(LabelEdit::new().name(bad).json().is_err(), "{bad}");
        }
        assert!(!format!("{:?}", LabelEdit::new().name("Secret")).contains("Secret"));
        assert!(user_label(&SystemLabel::Inbox.id()).is_err());
    }
}
