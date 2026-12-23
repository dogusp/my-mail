//! Automatic replies ("out of office"): `automaticRepliesSetting` of the mailbox's settings
//! (<https://learn.microsoft.com/graph/api/resources/automaticrepliessetting>, and
//! `user-get-mailboxsettings` / `user-update-mailboxsettings`, read 2026-12-22). The scope the app
//! has, `MailboxSettings.ReadWrite`, allows both.

use std::fmt;

use reqwest::header::HeaderValue;
use serde_json::{Value, json};

use crate::client::{Call, GraphClient, Repeat, Request, unexpected};
use crate::error::GraphError;
use crate::tokens::AccessTokens;
use crate::wall_time::WallTime;

/// The longest reply kept or sent, in bytes. Outlook's own replies are a few kilobytes of HTML.
const MAX_REPLY_BYTES: usize = 1024 * 1024;

/// When the mailbox answers by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplyPeriod {
    /// Not at all.
    Off,
    /// Until it is turned off.
    Always,
    /// Between two times.
    Between {
        /// The first moment.
        start: WallTime,
        /// The end.
        end: WallTime,
    },
}

/// Who outside the organisation gets an answer (`externalAudienceScope`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutsideAudience {
    /// Nobody.
    Nobody,
    /// Only people in the user's contacts.
    Contacts,
    /// Everybody.
    Everybody,
}

/// The mailbox's automatic replies.
///
/// The texts are HTML from the server: untrusted like a message's body, to be sanitised before
/// anything shows them. `Debug` shows their sizes only.
#[derive(Clone, PartialEq, Eq)]
pub struct AutomaticReplies {
    /// When.
    pub period: ReplyPeriod,
    /// Who outside the organisation.
    pub outside: OutsideAudience,
    /// The answer to colleagues, as HTML.
    pub inside_reply: String,
    /// The answer to everybody else, as HTML.
    pub outside_reply: String,
}

impl fmt::Debug for AutomaticReplies {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AutomaticReplies")
            .field("period", &self.period)
            .field("outside", &self.outside)
            .field("inside_reply_bytes", &self.inside_reply.len())
            .field("outside_reply_bytes", &self.outside_reply.len())
            .finish()
    }
}

/// A change of the automatic replies. What is `None` stays as the mailbox has it.
///
/// Microsoft: "Existing properties that are not included in the request body will maintain their previous values
/// [...]. For best performance you shouldn't include existing values that haven't changed"; its first example sets
/// the status and the two times alone and gets the whole setting back
/// (<https://learn.microsoft.com/graph/api/user-update-mailboxsettings>, read 2026-12-23).
#[derive(Clone, PartialEq, Eq, Default)]
pub struct AutomaticRepliesChange {
    /// When.
    pub period: Option<ReplyPeriod>,
    /// Who outside the organisation.
    pub outside: Option<OutsideAudience>,
    /// The answer to colleagues, as HTML.
    pub inside_reply: Option<String>,
    /// The answer to everybody else, as HTML.
    pub outside_reply: Option<String>,
}

impl From<AutomaticReplies> for AutomaticRepliesChange {
    /// All of them.
    fn from(all: AutomaticReplies) -> Self {
        Self {
            period: Some(all.period),
            outside: Some(all.outside),
            inside_reply: Some(all.inside_reply),
            outside_reply: Some(all.outside_reply),
        }
    }
}

impl fmt::Debug for AutomaticRepliesChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bytes = |text: &Option<String>| text.as_ref().map(String::len);
        f.debug_struct("AutomaticRepliesChange")
            .field("period", &self.period)
            .field("outside", &self.outside)
            .field("inside_reply_bytes", &bytes(&self.inside_reply))
            .field("outside_reply_bytes", &bytes(&self.outside_reply))
            .finish()
    }
}

impl<T: AccessTokens> GraphClient<T> {
    /// The mailbox's automatic replies.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn automatic_replies(&self) -> Result<AutomaticReplies, GraphError> {
        let url = self.me(["mailboxSettings", "automaticRepliesSetting"]);
        let body = self.get(url, Request::Plain, &[]).await?;
        parse(&body.json()?).map_err(|problem| unexpected(body.status, problem))
    }

    /// The name of the mailbox's time zone, as Microsoft keeps it: usually Windows' (`Turkey Standard
    /// Time`), sometimes IANA's. `None` when there is none that can be used.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn mailbox_time_zone(&self) -> Result<Option<String>, GraphError> {
        let url = self.me(["mailboxSettings", "timeZone"]);
        let body = self.get(url, Request::Plain, &[]).await?;
        let zone = body.json()?;
        let zone = zone.get("value").and_then(Value::as_str);
        // Read as the zone of a time is.
        let zone = zone.and_then(|zone| WallTime::midnight((2000, 1, 1), zone));
        Ok(zone.map(|time| time.zone().to_owned()))
    }

    /// Changes the mailbox's automatic replies; the answer is all that the mailbox keeps then.
    ///
    /// While they are off, or on without an end, a period the mailbox had stays stored there
    /// unused.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; Graph refuses a period that is over. An answer that leaves out what was not changed
    /// is refused too: taken for the whole, it would show empty texts.
    pub async fn change_automatic_replies(
        &self,
        change: &AutomaticRepliesChange,
    ) -> Result<AutomaticReplies, GraphError> {
        let texts = [&change.inside_reply, &change.outside_reply];
        if texts.iter().any(|text| {
            text.as_ref()
                .is_some_and(|text| text.len() > MAX_REPLY_BYTES)
        }) {
            return Err(GraphError::InvalidInput("the automatic reply is too long"));
        }
        if *change == AutomaticRepliesChange::default() {
            return Err(GraphError::InvalidInput(
                "nothing of the automatic replies is to be changed",
            ));
        }
        let call = Call::patch(self.me(["mailboxSettings"]), Repeat::Harmless)
            .prefer(HeaderValue::from_static("return=representation"))
            .json(&json!({ "automaticRepliesSetting": to_json(change) }));
        self.answer(&call, |settings| {
            let setting = settings
                .get("automaticRepliesSetting")
                .ok_or("the answer has no automatic replies")?;
            let has = |name| setting.get(name).is_some();
            if !has("internalReplyMessage") || !has("externalReplyMessage") {
                return Err("the answer has not all of the automatic replies");
            }
            parse(setting)
        })
        .await
    }
}

fn to_json(change: &AutomaticRepliesChange) -> Value {
    let mut setting = json!({});
    if let Some(period) = &change.period {
        setting["status"] = json!(match period {
            ReplyPeriod::Off => "disabled",
            ReplyPeriod::Always => "alwaysEnabled",
            ReplyPeriod::Between { .. } => "scheduled",
        });
        if let ReplyPeriod::Between { start, end } = period {
            setting["scheduledStartDateTime"] = start.to_json();
            setting["scheduledEndDateTime"] = end.to_json();
        }
    }
    if let Some(outside) = change.outside {
        setting["externalAudience"] = json!(match outside {
            OutsideAudience::Nobody => "none",
            OutsideAudience::Contacts => "contactsOnly",
            OutsideAudience::Everybody => "all",
        });
    }
    if let Some(text) = &change.inside_reply {
        setting["internalReplyMessage"] = json!(text);
    }
    if let Some(text) = &change.outside_reply {
        setting["externalReplyMessage"] = json!(text);
    }
    setting
}

/// An `automaticRepliesSetting`. An unknown status or audience is refused: showing "off" for
/// something this version does not know could leave a user's absence unanswered.
pub(crate) fn parse(setting: &Value) -> Result<AutomaticReplies, &'static str> {
    let word = |name: &str| {
        setting
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    let time = |name: &str| setting.get(name).and_then(WallTime::from_json);
    let reply = |name: &str| match setting.get(name) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(text)) if text.len() <= MAX_REPLY_BYTES => Ok(text.clone()),
        Some(Value::String(_)) => Err("an automatic reply is far too long"),
        Some(_) => Err("an automatic reply is not text"),
    };
    Ok(AutomaticReplies {
        period: match word("status").as_str() {
            "disabled" => ReplyPeriod::Off,
            "alwaysenabled" => ReplyPeriod::Always,
            "scheduled" => ReplyPeriod::Between {
                start: time("scheduledStartDateTime")
                    .ok_or("the automatic replies have no usable start")?,
                end: time("scheduledEndDateTime")
                    .ok_or("the automatic replies have no usable end")?,
            },
            _ => return Err("the automatic replies have an unknown status"),
        },
        outside: match word("externalAudience").as_str() {
            "none" => OutsideAudience::Nobody,
            "contactsonly" => OutsideAudience::Contacts,
            "all" => OutsideAudience::Everybody,
            _ => return Err("the automatic replies have an unknown audience"),
        },
        inside_reply: reply("internalReplyMessage")?,
        outside_reply: reply("externalReplyMessage")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn away() -> AutomaticReplies {
        AutomaticReplies {
            period: ReplyPeriod::Between {
                start: WallTime::new((2026, 12, 24), (18, 0, 0), "Europe/Istanbul").unwrap(),
                end: WallTime::new((2027, 1, 4), (9, 0, 0), "Europe/Istanbul").unwrap(),
            },
            outside: OutsideAudience::Contacts,
            inside_reply: "<p>Back in January</p>".into(),
            outside_reply: String::new(),
        }
    }

    #[test]
    fn what_is_written_reads_back() {
        for (period, outside) in [
            (away().period, OutsideAudience::Contacts),
            (ReplyPeriod::Always, OutsideAudience::Everybody),
            (ReplyPeriod::Off, OutsideAudience::Nobody),
        ] {
            let replies = AutomaticReplies {
                period,
                outside,
                ..away()
            };
            assert_eq!(parse(&to_json(&replies.clone().into())), Ok(replies));
        }
        // A period belongs to the scheduled ones only.
        let always = AutomaticReplies {
            period: ReplyPeriod::Always,
            ..away()
        };
        assert_eq!(to_json(&always.into()).get("scheduledStartDateTime"), None);
    }

    #[test]
    fn what_cannot_be_read_is_refused() {
        let good = to_json(&away().into());
        for (field, bad, problem) in [
            (
                "status",
                json!("paused"),
                "the automatic replies have an unknown status",
            ),
            (
                "status",
                json!(null),
                "the automatic replies have an unknown status",
            ),
            (
                "externalAudience",
                json!("some"),
                "the automatic replies have an unknown audience",
            ),
            (
                "scheduledStartDateTime",
                json!(null),
                "the automatic replies have no usable start",
            ),
            (
                "scheduledEndDateTime",
                json!({}),
                "the automatic replies have no usable end",
            ),
            (
                "internalReplyMessage",
                json!(1),
                "an automatic reply is not text",
            ),
            (
                "externalReplyMessage",
                json!("x".repeat(MAX_REPLY_BYTES + 1)),
                "an automatic reply is far too long",
            ),
        ] {
            let mut setting = good.clone();
            setting[field] = bad;
            assert_eq!(parse(&setting), Err(problem), "{field}");
        }
        assert!(parse(&json!([])).is_err());
        assert!(!format!("{:?}", away()).contains("January"));
        let change = AutomaticRepliesChange::from(away());
        assert!(!format!("{change:?}").contains("January"));
    }
}
