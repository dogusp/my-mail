//! Automatic replies, the same for every provider that has them.

use std::fmt;

use my_mail_graph::{AccessTokens, OutsideAudience, WallTime};
use my_mail_model::Timestamp;

use crate::client::Client;
use crate::error::ProviderError;

/// When the mailbox answers by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplyPeriod {
    /// Not at all.
    Off,
    /// Until it is turned off; since or from this moment on, where the server says it. Only Gmail does.
    Always(Option<Timestamp>),
    /// Between two times.
    Between {
        /// The first moment.
        start: WallTime,
        /// The end.
        end: WallTime,
    },
}

/// Whom the replies are narrowed to at Google, where everybody gets the same text. my-mail doesn't change it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Narrowed {
    /// Those in the contacts.
    Contacts,
    /// Those in the organisation.
    Organisation,
    /// Those who are in both.
    ContactsInOrganisation,
}

/// The mailbox's automatic replies.
///
/// The texts are HTML from the server: untrusted like a message's body, to be sanitised before anything shows them. `Debug`
/// shows their sizes only.
#[derive(Clone, PartialEq, Eq)]
pub struct AutomaticReplies {
    /// When.
    pub period: ReplyPeriod,
    /// Who outside the organisation.
    pub outside: OutsideAudience,
    /// Whom they are narrowed to, where that is no question of inside and outside.
    pub narrowed: Option<Narrowed>,
    /// The answer to colleagues, as HTML.
    pub inside_reply: String,
    /// The answer to everybody else, as HTML. The same as the other where there is only one
    /// ([`Client::has_one_reply_text`]).
    pub outside_reply: String,
}

impl fmt::Debug for AutomaticReplies {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AutomaticReplies")
            .field("period", &self.period)
            .field("outside", &self.outside)
            .field("narrowed", &self.narrowed)
            .field("inside_reply_bytes", &self.inside_reply.len())
            .field("outside_reply_bytes", &self.outside_reply.len())
            .finish()
    }
}

/// A change of the automatic replies. What is `None` stays as the mailbox has it.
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

impl From<my_mail_graph::ReplyPeriod> for ReplyPeriod {
    fn from(period: my_mail_graph::ReplyPeriod) -> Self {
        use my_mail_graph::ReplyPeriod as Graph;
        match period {
            Graph::Off => Self::Off,
            Graph::Always => Self::Always(None),
            Graph::Between { start, end } => Self::Between { start, end },
        }
    }
}

impl From<ReplyPeriod> for my_mail_graph::ReplyPeriod {
    /// Microsoft has no beginning for replies without an end.
    fn from(period: ReplyPeriod) -> Self {
        match period {
            ReplyPeriod::Off => Self::Off,
            ReplyPeriod::Always(_) => Self::Always,
            ReplyPeriod::Between { start, end } => Self::Between { start, end },
        }
    }
}

impl From<my_mail_graph::AutomaticReplies> for AutomaticReplies {
    fn from(replies: my_mail_graph::AutomaticReplies) -> Self {
        Self {
            period: replies.period.into(),
            outside: replies.outside,
            narrowed: None,
            inside_reply: replies.inside_reply,
            outside_reply: replies.outside_reply,
        }
    }
}

impl From<AutomaticRepliesChange> for my_mail_graph::AutomaticRepliesChange {
    fn from(change: AutomaticRepliesChange) -> Self {
        Self {
            period: change.period.map(Into::into),
            outside: change.outside,
            inside_reply: change.inside_reply,
            outside_reply: change.outside_reply,
        }
    }
}

impl<T> Client<T> {
    /// Whether everybody gets the same answer, whatever kind of account it is. Then who gets one is not asked either: what was
    /// chosen at the provider stays.
    #[must_use]
    pub const fn has_one_reply_text(&self) -> bool {
        matches!(self, Self::Gmail(_))
    }
}

/// Automatic replies, where the mailbox has them
/// ([`Capabilities::automatic_replies`](my_mail_model::Capabilities::automatic_replies)).
impl<T: AccessTokens> Client<T> {
    /// The mailbox's automatic replies.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; [`ErrorKind::Unsupported`](crate::ErrorKind::Unsupported) where there are none.
    pub async fn automatic_replies(&self) -> Result<AutomaticReplies, ProviderError> {
        match self {
            Self::Graph(client) => Ok(client.automatic_replies().await?.into()),
            Self::Gmail(mailbox) => mailbox.automatic_replies().await,
            Self::Imap(_) => Err(ProviderError::Unsupported(self.server_name())),
        }
    }

    /// Changes them; the answer is all that the mailbox has then.
    ///
    /// # Errors
    ///
    /// As [`Self::automatic_replies`]; whether the change may have been made all the same says
    /// [`ProviderError::may_have_arrived`].
    pub async fn change_automatic_replies(
        &self,
        change: AutomaticRepliesChange,
    ) -> Result<AutomaticReplies, ProviderError> {
        match self {
            Self::Graph(client) => Ok(client
                .change_automatic_replies(&change.into())
                .await?
                .into()),
            Self::Gmail(mailbox) => mailbox.change_automatic_replies(change).await,
            Self::Imap(_) => Err(ProviderError::Unsupported(self.server_name())),
        }
    }

    /// The name of the mailbox's time zone, Windows' or IANA's; `None` where the server has none.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`].
    pub async fn mailbox_time_zone(&self) -> Result<Option<String>, ProviderError> {
        match self {
            Self::Graph(client) => Ok(client.mailbox_time_zone().await?),
            Self::Gmail(_) | Self::Imap(_) => Ok(None),
        }
    }
}
