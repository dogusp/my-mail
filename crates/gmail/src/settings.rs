//! Settings kept by Gmail itself: the automatic reply, the filters, and the addresses mail is sent
//! from.
//!
//! Reading them works with the permission every sign-in has; writing needs `gmail.settings.basic`
//! ([`GMAIL_SETTINGS`](crate::sign_in::scope::GMAIL_SETTINGS)), and without it ends in
//! [`ErrorKind::PermissionMissing`](crate::ErrorKind::PermissionMissing).

use std::fmt;

use my_mail_model::{EmailAddress, Timestamp};
use serde_json::{Value, json};

use crate::client::{Call, GmailClient, Repeat};
use crate::error::GmailError;
use crate::ids::{FilterId, LabelId};
use crate::messages::{label_ids, number};
use crate::text;
use crate::tokens::AccessTokens;

/// The largest text of an automatic reply or a signature read or sent, in bytes. Gmail's page takes
/// about ten thousand characters.
const MAX_HTML_BYTES: usize = 1024 * 1024;
/// The longest line of a setting kept, in characters.
const MAX_LINE_CHARS: usize = 2_000;
/// The most filters: "there is a limit of 1,000 filters per account"
/// (users.settings.filters.create).
const MAX_FILTERS: usize = 1_000;
/// The most send-as addresses read.
const MAX_ADDRESSES: usize = 1_000;

/// The automatic reply. `Debug` shows whether it is on and when, never its text.
#[derive(Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Vacation {
    /// Whether Gmail answers.
    pub is_on: bool,
    /// Text put before the subject.
    pub subject: String,
    /// The answer as HTML. Gmail cleans it before it keeps it; what comes from there is still shown
    /// only through crates/sanitize.
    pub html: String,
    /// The answer as text; when there is HTML too, that counts.
    pub text: String,
    /// Answers only people in the contacts.
    pub only_contacts: bool,
    /// Answers only people of the same organisation. Only for Google Workspace.
    pub only_domain: bool,
    /// From when on.
    pub from: Option<Timestamp>,
    /// Until when.
    pub until: Option<Timestamp>,
}

impl fmt::Debug for Vacation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vacation")
            .field("is_on", &self.is_on)
            .field("only_contacts", &self.only_contacts)
            .field("only_domain", &self.only_domain)
            .field("from", &self.from)
            .field("until", &self.until)
            .finish_non_exhaustive()
    }
}

impl Vacation {
    fn parse(value: &Value) -> Result<Self, &'static str> {
        let body = |field: &str| {
            let text = value[field].as_str().unwrap_or_default();
            if text.len() > MAX_HTML_BYTES {
                return Err("the automatic reply is too large");
            }
            Ok(text.to_owned())
        };
        let moment = |field: &str| {
            number(&value[field])
                .and_then(|millis| i64::try_from(millis).ok())
                .filter(|millis| *millis > 0)
                .map(Timestamp::from_unix_millis)
        };
        let flag = |field: &str| value[field].as_bool().unwrap_or(false);
        if !value.is_object() {
            return Err("the automatic reply is none");
        }
        Ok(Self {
            is_on: flag("enableAutoReply"),
            subject: text::one_line(
                value["responseSubject"].as_str().unwrap_or_default(),
                MAX_LINE_CHARS,
            ),
            html: body("responseBodyHtml")?,
            text: body("responseBodyPlainText")?,
            only_contacts: flag("restrictToContacts"),
            only_domain: flag("restrictToDomain"),
            from: moment("startTime"),
            until: moment("endTime"),
        })
    }

    /// The whole setting, checked by the rules of
    /// <https://developers.google.com/workspace/gmail/api/reference/rest/v1/VacationSettings>.
    fn json(&self) -> Result<Value, GmailError> {
        let subject = text::one_line(&self.subject, MAX_LINE_CHARS);
        if self.html.len() > MAX_HTML_BYTES || self.text.len() > MAX_HTML_BYTES {
            return Err(GmailError::InvalidInput("the automatic reply is too large"));
        }
        if self.is_on && subject.is_empty() && self.html.is_empty() && self.text.is_empty() {
            return Err(GmailError::InvalidInput("the automatic reply is empty"));
        }
        if let (Some(from), Some(until)) = (self.from, self.until)
            && from >= until
        {
            return Err(GmailError::InvalidInput(
                "the automatic reply ends before it begins",
            ));
        }
        let mut body = json!({
            "enableAutoReply": self.is_on,
            "responseSubject": subject,
            "responseBodyHtml": self.html,
            "responseBodyPlainText": self.text,
            "restrictToContacts": self.only_contacts,
            "restrictToDomain": self.only_domain,
        });
        for (field, moment) in [("startTime", self.from), ("endTime", self.until)] {
            if let Some(moment) = moment {
                body[field] = moment.unix_millis().to_string().into();
            }
        }
        Ok(body)
    }
}

/// How a filter compares a message's size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterSize {
    /// Larger than so many bytes.
    Larger(u32),
    /// Smaller than so many bytes.
    Smaller(u32),
}

/// Which messages a filter is for: all it says has to fit. `Debug` shows only how much it says.
#[derive(Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct FilterCriteria {
    /// The sender's name or address.
    pub from: String,
    /// A recipient's name or address, whether To, Cc or Bcc.
    pub to: String,
    /// Words in the subject.
    pub subject: String,
    /// A search in Gmail's words that has to fit.
    pub query: String,
    /// A search in Gmail's words that must not fit.
    pub negated_query: String,
    /// It has a file.
    pub has_attachment: bool,
    /// Not chats.
    pub exclude_chats: bool,
    /// Its size.
    pub size: Option<FilterSize>,
}

impl fmt::Debug for FilterCriteria {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let said = self
            .lines()
            .iter()
            .filter(|(_, line)| !line.is_empty())
            .count();
        f.debug_struct("FilterCriteria")
            .field("lines", &said)
            .field("has_attachment", &self.has_attachment)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl FilterCriteria {
    fn lines(&self) -> [(&'static str, &str); 5] {
        [
            ("from", &self.from),
            ("to", &self.to),
            ("subject", &self.subject),
            ("query", &self.query),
            ("negatedQuery", &self.negated_query),
        ]
    }

    fn parse(value: &Value) -> Self {
        let line =
            |field: &str| text::one_line(value[field].as_str().unwrap_or_default(), MAX_LINE_CHARS);
        let size = number(&value["size"]).and_then(|size| u32::try_from(size).ok());
        Self {
            from: line("from"),
            to: line("to"),
            subject: line("subject"),
            query: line("query"),
            negated_query: line("negatedQuery"),
            has_attachment: value["hasAttachment"].as_bool().unwrap_or(false),
            exclude_chats: value["excludeChats"].as_bool().unwrap_or(false),
            size: match (value["sizeComparison"].as_str(), size) {
                (Some("larger"), Some(size)) => Some(FilterSize::Larger(size)),
                (Some("smaller"), Some(size)) => Some(FilterSize::Smaller(size)),
                _ => None,
            },
        }
    }

    fn json(&self) -> Result<Value, GmailError> {
        let mut body = json!({});
        for (field, line) in self.lines() {
            let line = text::one_line(line, usize::MAX);
            if line.chars().count() > MAX_LINE_CHARS {
                return Err(GmailError::InvalidInput("a line of the filter is too long"));
            }
            if !line.is_empty() {
                body[field] = line.into();
            }
        }
        if self.has_attachment {
            body["hasAttachment"] = true.into();
        }
        if let Some(size) = self.size {
            let (comparison, size) = match size {
                FilterSize::Larger(size) => ("larger", size),
                FilterSize::Smaller(size) => ("smaller", size),
            };
            // `int32` in Google's schema.
            if i32::try_from(size).is_err() {
                return Err(GmailError::InvalidInput(
                    "the size in the filter is too large",
                ));
            }
            body["size"] = size.into();
            body["sizeComparison"] = comparison.into();
        }
        if body == json!({}) {
            return Err(GmailError::InvalidInput(
                "the filter would fit every message",
            ));
        }
        if self.exclude_chats {
            body["excludeChats"] = true.into();
        }
        Ok(body)
    }
}

/// What a filter does with a message.
#[derive(Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct FilterAction {
    /// Labels it puts on: Trash deletes, Starred stars.
    pub add: Vec<LabelId>,
    /// Labels it takes off: Inbox archives, Unread marks as read, Spam keeps it out of there.
    pub remove: Vec<LabelId>,
    /// Where it forwards to. Only read: forwarding a mailbox elsewhere is not something my-mail
    /// sets up, and a filter with it is refused.
    pub forward: Option<String>,
}

impl fmt::Debug for FilterAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FilterAction")
            .field("add", &self.add)
            .field("remove", &self.remove)
            .field("forward", &self.forward.is_some())
            .finish()
    }
}

impl FilterAction {
    fn parse(value: &Value) -> Self {
        Self {
            add: label_ids(&value["addLabelIds"]),
            remove: label_ids(&value["removeLabelIds"]),
            forward: text::display_value(
                value["forward"].as_str().unwrap_or_default(),
                MAX_LINE_CHARS,
            ),
        }
    }

    fn json(&self) -> Result<Value, GmailError> {
        if self.forward.is_some() {
            return Err(GmailError::InvalidInput(
                "my-mail makes no filter that forwards",
            ));
        }
        if self.add.is_empty() && self.remove.is_empty() {
            return Err(GmailError::InvalidInput("the filter does nothing"));
        }
        // "Only one user-defined label" per filter (guides/filter_settings).
        if self
            .add
            .iter()
            .filter(|label| label.system().is_none())
            .count()
            > 1
        {
            return Err(GmailError::InvalidInput(
                "a filter puts on one label of the user's at most",
            ));
        }
        let mut body = json!({});
        if !self.add.is_empty() {
            body["addLabelIds"] = json!(LabelId::texts(&self.add));
        }
        if !self.remove.is_empty() {
            body["removeLabelIds"] = json!(LabelId::texts(&self.remove));
        }
        Ok(body)
    }
}

/// A filter: what Gmail does with new messages by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    /// Its id.
    pub id: FilterId,
    /// Which messages it is for.
    pub criteria: FilterCriteria,
    /// What it does.
    pub action: FilterAction,
}

impl Filter {
    fn parse(value: &Value) -> Result<Self, &'static str> {
        Ok(Self {
            id: value["id"]
                .as_str()
                .and_then(FilterId::new)
                .ok_or("a filter in the answer has no usable id")?,
            criteria: FilterCriteria::parse(&value["criteria"]),
            action: FilterAction::parse(&value["action"]),
        })
    }
}

/// An address the account may send from. `Debug` never shows it.
#[derive(Clone, PartialEq, Eq)]
pub struct SendAs {
    /// The address.
    pub address: EmailAddress,
    /// The name beside it; empty means the account's.
    pub name: String,
    /// Where answers go instead.
    pub reply_to: Option<EmailAddress>,
    /// The signature of Gmail's web page, as HTML: untrusted like any other.
    pub signature: String,
    /// The account's own address.
    pub is_primary: bool,
    /// The one a new message is from.
    pub is_default: bool,
    /// Whether mail may be sent from it: another address first has to be confirmed.
    pub is_usable: bool,
}

impl fmt::Debug for SendAs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SendAs")
            .field("is_primary", &self.is_primary)
            .field("is_default", &self.is_default)
            .field("is_usable", &self.is_usable)
            .finish_non_exhaustive()
    }
}

impl SendAs {
    fn parse(value: &Value) -> Result<Self, &'static str> {
        let signature = value["signature"].as_str().unwrap_or_default();
        let flag = |field: &str| value[field].as_bool().unwrap_or(false);
        Ok(Self {
            address: value["sendAsEmail"]
                .as_str()
                .and_then(|address| address.parse().ok())
                .ok_or("an address in the answer is none")?,
            name: text::one_line(
                value["displayName"].as_str().unwrap_or_default(),
                MAX_LINE_CHARS,
            ),
            reply_to: value["replyToAddress"]
                .as_str()
                .and_then(|address| address.parse().ok()),
            // One that is too large is left out: the address is still good.
            signature: Some(signature)
                .filter(|html| html.len() <= MAX_HTML_BYTES)
                .unwrap_or_default()
                .to_owned(),
            is_primary: flag("isPrimary"),
            is_default: flag("isDefault"),
            // "This setting only applies to custom "from" aliases": the own address has none.
            is_usable: value["verificationStatus"]
                .as_str()
                .is_none_or(|status| status == "accepted"),
        })
    }
}

/// The list `field` of an answer.
fn list<I>(
    value: &Value,
    field: &str,
    most: usize,
    parse: impl Fn(&Value) -> Result<I, &'static str>,
) -> Result<Vec<I>, &'static str> {
    let items = value[field].as_array().map_or(&[][..], Vec::as_slice);
    if items.len() > most {
        return Err("the list in the answer is too long");
    }
    items.iter().map(parse).collect()
}

impl<T: AccessTokens> GmailClient<T> {
    /// The automatic reply. One quota unit.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`].
    pub async fn vacation(&self) -> Result<Vacation, GmailError> {
        self.json(&Call::get(self.me(["settings", "vacation"]), 1))
            .await?
            .read(Vacation::parse)
    }

    /// Sets the automatic reply as a whole, and gives it as Gmail keeps it. Five quota units.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`].
    pub async fn set_vacation(&self, vacation: &Vacation) -> Result<Vacation, GmailError> {
        let call = Call::put(self.me(["settings", "vacation"]), 5).json(&vacation.json()?);
        self.json(&call).await?.read(Vacation::parse)
    }

    /// Every filter. One quota unit.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`].
    pub async fn filters(&self) -> Result<Vec<Filter>, GmailError> {
        self.json(&Call::get(self.me(["settings", "filters"]), 1))
            .await?
            .read(|value| list(value, "filter", MAX_FILTERS, Filter::parse))
    }

    /// Makes a filter for new messages. Five quota units. Gmail cannot change one: make the new
    /// one, then delete the old one.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`]. After [`GmailError::OutcomeUnknown`] look for it in
    /// [`GmailClient::filters`].
    pub async fn create_filter(
        &self,
        criteria: &FilterCriteria,
        action: &FilterAction,
    ) -> Result<Filter, GmailError> {
        let body = json!({"criteria": criteria.json()?, "action": action.json()?});
        let call = Call::post(self.me(["settings", "filters"]), Repeat::Never, 5).json(&body);
        self.json(&call).await?.read(Filter::parse)
    }

    /// Deletes a filter. Five quota units. One that is gone already is no error.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`] but "not found".
    pub async fn delete_filter(&self, id: &FilterId) -> Result<(), GmailError> {
        let url = self.me(["settings", "filters", id.as_str()]);
        match self.done(&Call::delete(url, 5)).await {
            Err(error) if error.is_not_found() => Ok(()),
            done => done,
        }
    }

    /// The addresses the account may send from, with their signatures. One quota unit.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`].
    pub async fn send_as(&self) -> Result<Vec<SendAs>, GmailError> {
        self.json(&Call::get(self.me(["settings", "sendAs"]), 1))
            .await?
            .read(|value| list(value, "sendAs", MAX_ADDRESSES, SendAs::parse))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::SystemLabel;

    #[test]
    fn an_automatic_reply_comes_back_as_it_was_set() {
        let vacation = Vacation {
            is_on: true,
            subject: "Away".to_owned(),
            html: "<p>Back on Monday</p>".to_owned(),
            only_contacts: true,
            from: Some(Timestamp::from_unix_millis(1000)),
            until: Some(Timestamp::from_unix_millis(2000)),
            ..Vacation::default()
        };
        let body = vacation.json().unwrap();
        assert_eq!(body["startTime"], "1000");
        assert_eq!(Vacation::parse(&body).unwrap(), vacation);
        assert!(!format!("{vacation:?}").contains("Monday"));
        // What Gmail answers when it was never set.
        assert_eq!(
            Vacation::parse(&json!({"enableAutoReply": false})).unwrap(),
            Vacation::default()
        );
        assert!(Vacation::parse(&json!([])).is_err());
        let large = json!({"responseBodyHtml": "x".repeat(MAX_HTML_BYTES + 1)});
        assert!(Vacation::parse(&large).is_err());
    }

    #[test]
    fn an_automatic_reply_gmail_would_refuse_is_not_sent() {
        let on = Vacation {
            is_on: true,
            ..Vacation::default()
        };
        assert!(on.json().is_err());
        assert!(Vacation::default().json().is_ok());
        let turned = Vacation {
            from: Some(Timestamp::from_unix_millis(5)),
            until: Some(Timestamp::from_unix_millis(5)),
            ..Vacation::default()
        };
        assert!(turned.json().is_err());
        let large = Vacation {
            text: "x".repeat(MAX_HTML_BYTES + 1),
            ..Vacation::default()
        };
        assert!(large.json().is_err());
    }

    #[test]
    fn a_filter_comes_back_as_it_was_made() {
        let criteria = FilterCriteria {
            from: "ada@example.com".to_owned(),
            has_attachment: true,
            exclude_chats: true,
            size: Some(FilterSize::Larger(5)),
            ..FilterCriteria::default()
        };
        let action = FilterAction {
            add: vec![SystemLabel::Starred.id(), LabelId::new("Label_1").unwrap()],
            remove: vec![SystemLabel::Inbox.id()],
            forward: None,
        };
        let body = json!({
            "id": "f1", "criteria": criteria.json().unwrap(), "action": action.json().unwrap()
        });
        let filter = Filter::parse(&body).unwrap();
        assert_eq!((&filter.criteria, &filter.action), (&criteria, &action));
        assert!(!format!("{filter:?}").contains("ada"));
        assert!(Filter::parse(&json!({})).is_err());
        let smaller = json!({"size": 9, "sizeComparison": "smaller"});
        assert_eq!(
            FilterCriteria::parse(&smaller).size,
            Some(FilterSize::Smaller(9))
        );
    }

    #[test]
    fn a_filter_gmail_would_refuse_is_not_sent() {
        let only_chats = FilterCriteria {
            exclude_chats: true,
            ..FilterCriteria::default()
        };
        assert!(only_chats.json().is_err());
        for (from, size) in [
            ("x".repeat(MAX_LINE_CHARS + 1), None),
            (String::new(), Some(FilterSize::Smaller(u32::MAX))),
        ] {
            let bad = FilterCriteria {
                from,
                size,
                ..FilterCriteria::default()
            };
            assert!(bad.json().is_err());
        }
        assert!(FilterAction::default().json().is_err());
        let two = FilterAction {
            add: ["Label_1", "Label_2"]
                .map(|id| LabelId::new(id).unwrap())
                .to_vec(),
            ..FilterAction::default()
        };
        assert!(two.json().is_err());
        let forward = FilterAction::parse(&json!({
            "forward": "x@example.com", "removeLabelIds": ["INBOX"]
        }));
        assert_eq!(forward.forward.as_deref(), Some("x@example.com"));
        assert!(forward.json().is_err());
        assert!(!format!("{forward:?}").contains("example.com"));
    }

    #[test]
    fn send_as_addresses_are_read() {
        let own = SendAs::parse(&json!({
            "sendAsEmail": "ada@example.com", "displayName": "Ada", "replyToAddress": "",
            "signature": "<b>Ada</b>", "isPrimary": true, "isDefault": true,
        }))
        .unwrap();
        assert!(own.is_usable && own.is_primary && own.is_default);
        assert_eq!(own.reply_to, None);
        assert!(!format!("{own:?}").contains("Ada"));
        let other = SendAs::parse(&json!({
            "sendAsEmail": "x@example.com", "verificationStatus": "pending",
            "signature": "x".repeat(MAX_HTML_BYTES + 1)
        }))
        .unwrap();
        assert!(!other.is_usable && other.signature.is_empty());
        assert!(SendAs::parse(&json!({"sendAsEmail": ""})).is_err());
        assert!(list(&json!({"x": [1, 2]}), "x", 1, |_| Ok(())).is_err());
        assert_eq!(list(&json!({}), "x", 1, |_| Ok(())), Ok(Vec::new()));
    }
}
