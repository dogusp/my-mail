//! The headers of a message.

use std::fmt;

use my_mail_compose::MessageIdHeader;
use my_mail_model::{ClaimedAddress, DisplayName, Importance, Mailbox, Subject, Timestamp};
use percent_encoding::percent_decode_str;

use super::{Content, Mime, Part, Protection};
use crate::charset::header_text;
use crate::header::address::Addresses;
use crate::header::date::parse_date;
use crate::header::unfold;
use crate::header::word::decode_words;

/// The most ids read of one header. An answer names far fewer.
const MAX_IDS: usize = 1000;

/// A message: the whole one, or one inside another. What its headers say is what its sender wrote.
#[derive(Clone, Copy)]
pub struct MessageView<'m> {
    mime: &'m Mime,
    root: usize,
}

impl fmt::Debug for MessageView<'_> {
    /// The size only.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MessageView")
            .field("bytes", &self.raw().len())
            .finish_non_exhaustive()
    }
}

/// Text from a header, such as a string in IMAP's `ENVELOPE`, on one line and with its encoded words
/// read (RFC 2047).
#[must_use]
pub fn decode_header_text(raw: &[u8]) -> String {
    text_line(&header_text(raw, None))
}

fn text_line(field: &str) -> String {
    // An encoded word can hold a line break.
    decode_words(&unfold(field))
        .replace(char::is_control, " ")
        .trim()
        .to_owned()
}

impl<'m> MessageView<'m> {
    /// `root` is the part of `mime` that is the whole of this message.
    pub(super) const fn new(mime: &'m Mime, root: usize) -> Self {
        Self { mime, root }
    }

    /// The bytes of the message, as they came.
    #[must_use]
    pub fn raw(&self) -> &'m [u8] {
        self.root().raw()
    }

    /// Its body: the part everything else is in.
    #[must_use]
    pub const fn root(&self) -> Part<'m> {
        Part::new(self.mime, self.root)
    }

    /// Its parts, without those of the messages in it.
    pub fn parts(&self) -> impl Iterator<Item = Part<'m>> + use<'m> {
        let (mime, root) = (self.mime, self.root);
        (root..mime.tree.nodes.len())
            .filter(move |at| mime.tree.nodes[*at].root == root)
            .map(move |at| Part::new(mime, at))
    }

    /// What a reader is shown of it. Text that is signed or encrypted is not in it, only where it stands:
    /// see [`Block::Protected`](super::Block::Protected).
    #[must_use]
    pub fn content(&self) -> Content<'m> {
        Content::of(self)
    }

    /// Whether it is signed or encrypted as a whole. Its headers are not: a good signature says who wrote
    /// the text, and `From` and `Subject` can say anything. The signer has to be compared with
    /// [`from`](Self::from) before the message is shown as signed by its sender.
    #[must_use]
    pub fn protection(&self) -> Option<Protection<'m>> {
        self.root().protection()
    }

    /// The charset of the text, which headers written against the rules are often in.
    pub(super) fn charset_label(&self) -> Option<&'m str> {
        self.root().parameter("charset")
    }

    /// The text of every field with this name, line breaks included.
    fn fields(&self, name: &str) -> impl Iterator<Item = std::borrow::Cow<'m, str>> + use<'m> {
        let label = self.charset_label();
        self.root()
            .values(name)
            .map(move |value| header_text(value, label))
    }

    /// The first field with this name: a second one is a mistake or a trick, and other programs show
    /// the first.
    fn first(&self, name: &str) -> Option<std::borrow::Cow<'m, str>> {
        self.fields(name).next()
    }

    /// Any header as text on one line, with its encoded words read: the first of this name.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<String> {
        self.first(name).map(|field| text_line(&field))
    }

    /// The same for every field of this name, in order.
    pub fn headers(&self, name: &str) -> impl Iterator<Item = String> + use<'m> {
        self.fields(name).map(|field| text_line(&field))
    }

    /// What servers on its way found out about where it is from (`Authentication-Results`), the one written last first.
    /// **Anybody can have written any of them**: see [`AuthenticationResults::server`](crate::AuthenticationResults::server). What
    /// can't be read is left out.
    pub fn authentication_results(
        &self,
    ) -> impl Iterator<Item = crate::AuthenticationResults> + use<'m> {
        self.fields("authentication-results")
            .filter_map(|field| crate::AuthenticationResults::read(&field))
    }

    /// A parameter of its own `Content-Type`.
    #[must_use]
    pub fn parameter(&self, name: &str) -> Option<&'m str> {
        self.root().parameter(name)
    }

    /// The message in it, if it is nothing but the wrapping of one (`message/rfc822`).
    #[must_use]
    pub fn wrapped(&self) -> Option<Self> {
        self.root().message()
    }

    /// Whether it says it is from more than one: in several `From` fields, which no honest program writes,
    /// or in one, which the standard allows and hardly anybody does. Which of them another program, or
    /// a server that checked the sender, looked at is not known: show [all of them](Self::from_all).
    #[must_use]
    pub fn has_several_from(&self) -> bool {
        self.root().values("from").nth(1).is_some() || self.from_all().mailboxes.len() > 1
    }

    /// The first with an address; a name alone only when there is no address at all.
    fn one_address(&self, name: &str) -> Option<Mailbox> {
        let mut all = self.addresses(name).mailboxes;
        let first = all.iter().position(|one| !one.address.is_empty());
        (!all.is_empty()).then(|| all.swap_remove(first.unwrap_or_default()))
    }

    fn addresses(&self, name: &str) -> Addresses {
        let mut all = Addresses::default();
        for field in self.fields(name) {
            all.read(&field);
        }
        all
    }

    /// Everybody it says it is from, of every `From` field.
    #[must_use]
    pub fn from_all(&self) -> Addresses {
        self.addresses("from")
    }

    /// Who it says it is from: the first, when [there are several](Self::has_several_from).
    #[must_use]
    pub fn from(&self) -> Option<Mailbox> {
        self.one_address("from")
    }

    /// Who sent it, when somebody did for the [`from`](Self::from) person.
    #[must_use]
    pub fn sender(&self) -> Option<Mailbox> {
        self.one_address("sender")
    }

    /// Where answers should go.
    #[must_use]
    pub fn reply_to(&self) -> Addresses {
        self.addresses("reply-to")
    }

    /// Its To recipients.
    #[must_use]
    pub fn to(&self) -> Addresses {
        self.addresses("to")
    }

    /// Its Cc recipients.
    #[must_use]
    pub fn cc(&self) -> Addresses {
        self.addresses("cc")
    }

    /// Its Bcc recipients: in a draft, and in the sender's own copy.
    #[must_use]
    pub fn bcc(&self) -> Addresses {
        self.addresses("bcc")
    }

    /// The address of the mailing list it came through (`List-Post`, RFC 2369).
    #[must_use]
    pub fn list_post(&self) -> Option<Mailbox> {
        let field = unfold(&self.first("list-post")?);
        field.split('<').skip(1).find_map(|url| {
            let (scheme, address) = url.split('>').next()?.trim().split_once(':')?;
            if !scheme.eq_ignore_ascii_case("mailto") {
                return None;
            }
            let address = percent_decode_str(address.split('?').next()?);
            let address = ClaimedAddress::new(&address.decode_utf8().ok()?);
            (!address.is_empty()).then(|| Mailbox {
                name: DisplayName::default(),
                address,
            })
        })
    }

    /// Its subject.
    #[must_use]
    pub fn subject(&self) -> Subject {
        self.header("subject")
            .map_or_else(Subject::default, |text| Subject::new(&text))
    }

    /// When it says it was sent.
    #[must_use]
    pub fn date(&self) -> Option<Timestamp> {
        parse_date(&unfold(&self.first("date")?))
    }

    /// When the last server got it, by the `Received` field that server put on top. For a message from
    /// a file: the time a server gives is better.
    #[must_use]
    pub fn received_at(&self) -> Option<Timestamp> {
        let field = unfold(&self.first("received")?);
        parse_date(field.rsplit_once(';')?.1)
    }

    fn ids(&self, name: &str) -> Vec<MessageIdHeader> {
        let Some(field) = self.first(name) else {
            return Vec::new();
        };
        let field = unfold(&field);
        let is_id = |id: &str| format!("<{id}>").parse().ok();
        if !field.contains('<') {
            // Without the brackets it needs.
            return field
                .split_whitespace()
                .filter(|word| word.contains('@'))
                .filter_map(is_id)
                .take(MAX_IDS)
                .collect();
        }
        field
            .split('<')
            .skip(1)
            .filter_map(|part| {
                let id = part.split_once('>')?.0;
                // A long one can have been folded.
                is_id(&id.replace([' ', '\t'], ""))
            })
            .take(MAX_IDS)
            .collect()
    }

    /// Its `Message-ID`.
    #[must_use]
    pub fn message_id(&self) -> Option<MessageIdHeader> {
        self.ids("message-id").into_iter().next()
    }

    /// The messages it answers.
    #[must_use]
    pub fn in_reply_to(&self) -> Vec<MessageIdHeader> {
        self.ids("in-reply-to")
    }

    /// The messages before it in the conversation, the oldest first.
    #[must_use]
    pub fn references(&self) -> Vec<MessageIdHeader> {
        self.ids("references")
    }

    /// How important it says it is.
    #[must_use]
    pub fn importance(&self) -> Importance {
        for name in ["importance", "x-priority", "x-msmail-priority", "priority"] {
            let Some(value) = self.header(name) else {
                continue;
            };
            let value = value.to_ascii_lowercase();
            let is = |words: &[&str]| words.iter().any(|word| value.starts_with(word));
            if is(&["high", "urgent", "1", "2"]) {
                return Importance::High;
            }
            if is(&["low", "non-urgent", "4", "5"]) {
                return Importance::Low;
            }
        }
        Importance::Normal
    }
}
