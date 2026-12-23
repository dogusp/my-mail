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

    /// Sets the mailbox's automatic replies, all of them; the answer is what the mailbox keeps.
    ///
    /// While they are off, or on without an end, a period the mailbox had stays stored there
    /// unused.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; Graph refuses a period that is over.
    pub async fn set_automatic_replies(
        &self,
        replies: &AutomaticReplies,
    ) -> Result<AutomaticReplies, GraphError> {
        if replies.inside_reply.len().max(replies.outside_reply.len()) > MAX_REPLY_BYTES {
            return Err(GraphError::InvalidInput("the automatic reply is too long"));
        }
        let call = Call::patch(self.me(["mailboxSettings"]), Repeat::Harmless)
            .prefer(HeaderValue::from_static("return=representation"))
            .json(&json!({ "automaticRepliesSetting": to_json(replies) }));
        self.answer(&call, |settings| {
            parse(
                settings
                    .get("automaticRepliesSetting")
                    .ok_or("the answer has no automatic replies")?,
            )
        })
        .await
    }
}

fn to_json(replies: &AutomaticReplies) -> Value {
    let mut setting = json!({
        "status": match &replies.period {
            ReplyPeriod::Off => "disabled",
            ReplyPeriod::Always => "alwaysEnabled",
            ReplyPeriod::Between { .. } => "scheduled",
        },
        "externalAudience": match replies.outside {
            OutsideAudience::Nobody => "none",
            OutsideAudience::Contacts => "contactsOnly",
            OutsideAudience::Everybody => "all",
        },
        "internalReplyMessage": replies.inside_reply,
        "externalReplyMessage": replies.outside_reply,
    });
    if let ReplyPeriod::Between { start, end } = &replies.period {
        setting["scheduledStartDateTime"] = start.to_json();
        setting["scheduledEndDateTime"] = end.to_json();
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
            assert_eq!(parse(&to_json(&replies)), Ok(replies));
        }
        // A period belongs to the scheduled ones only.
        let always = AutomaticReplies {
            period: ReplyPeriod::Always,
            ..away()
        };
        assert_eq!(to_json(&always).get("scheduledStartDateTime"), None);
    }

    #[test]
    fn what_cannot_be_read_is_refused() {
        let good = to_json(&away());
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
    }
}
